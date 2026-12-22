//! The client, run against the server of `examples/fake-lsp.rs`.

use std::{
    env, fs,
    ops::Range,
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use wend_core::{
    FilePath, Rope,
    actions::ActionsAnswer,
    completion::{CompletionAnswer, Trigger},
    config::Config,
    input::{HoverAnswer, Input},
    server::ServerState,
};

use crate::{
    files::testing,
    language::Languages,
    lsp::{Document, Lsp, Message},
    trust::Trust,
};

/// A client with a fake server for the language `x`, and a file of that language.
pub(super) struct Client {
    lsp: Option<Lsp>,
    answers: mpsc::Receiver<Input>,
    /// Everything the client has said so far.
    said: Vec<Input>,
    folder: PathBuf,
}

impl Client {
    /// Starts nothing yet: a server starts with its first document. `rules` come on top of an
    /// answer to `initialize` with `capabilities`.
    pub(super) fn new(name: &str, capabilities: &Value, mut rules: Vec<Value>) -> Self {
        let answer = json!({"reply": {"capabilities": capabilities}});
        rules.push(json!({"on": "initialize", "do": [answer]}));
        let config = format!(
            "[servers.fake]\ncommand = '{}'\nargs = ['''{}''']\n\
             [languages.x]\nendings = [\".x\"]\nservers = [\"fake\"]\n",
            program().display(),
            Value::Array(rules),
        );
        let grammars = Config::parse(&config).unwrap().grammars;
        let languages = Languages::new(&config, grammars, None).unwrap();
        let mut trust = Trust::default();
        let folder = testing::folder(name);
        trust.set(&folder, true).unwrap();
        let (input, answers) = mpsc::channel();
        Self {
            lsp: Some(Lsp::new(languages, trust, input)),
            answers,
            said: Vec::new(),
            folder,
        }
    }

    fn path(&self) -> FilePath {
        FilePath::new(&self.folder.join("a.x")).unwrap()
    }

    /// Says the file holds `text`, as the editor does when it is opened or edited.
    pub(super) fn document(&self, version: u64, text: &str) {
        let document = Document {
            language: "x".into(),
            version,
            rope: Rope::from(text),
        };
        let lsp = self.lsp.as_ref().expect("the client isn't stopped");
        lsp.document(self.path(), document);
    }

    /// Asks about byte `at` of the file, which holds `version`, as the request `id`.
    pub(super) fn hover(&self, id: u64, version: u64, at: usize) {
        let lsp = self.lsp.as_ref().expect("the client isn't stopped");
        lsp.hover(id, self.path(), version, at);
    }

    /// Asks what can be done about the bytes `range` of the file, which holds `version`, as the
    /// request `id`, with nothing wrong in it.
    pub(super) fn code_actions(&self, id: u64, version: u64, range: Range<usize>) {
        let lsp = self.lsp.as_ref().expect("the client isn't stopped");
        lsp.code_actions(id, self.path(), version, range, Box::default());
    }

    /// Asks what to complete at byte `at` of the file, which holds `version`, as the request
    /// `id`.
    pub(super) fn complete(&self, id: u64, version: u64, at: usize, trigger: Trigger) {
        let lsp = self.lsp.as_ref().expect("the client isn't stopped");
        lsp.completion(id, self.path(), version, at, trigger);
    }

    /// Takes the trust in the folder of the file away, as the user does with `:trust`.
    pub(super) fn distrust(&self) {
        let lsp = self.lsp.as_ref().expect("the client isn't stopped");
        lsp.trust(self.folder.as_path().into(), false);
    }

    /// Waits for the answer to hover request `id`.
    #[track_caller]
    pub(super) fn hovered(&mut self, id: u64) -> HoverAnswer {
        self.told("an answer to a hover", |input| match input {
            Input::Hover { id: of, answer } if *of == id => Some(answer.clone()),
            _ => None,
        })
    }

    /// Waits for the answer to completion request `id`.
    #[track_caller]
    pub(super) fn completed(&mut self, id: u64) -> CompletionAnswer {
        self.told("an answer to a completion", |input| match input {
            Input::Completion { id: of, answer } if *of == id => Some(answer.clone()),
            _ => None,
        })
    }

    /// Waits for the answer to code action request `id`.
    #[track_caller]
    pub(super) fn acted(&mut self, id: u64) -> ActionsAnswer {
        self.told(
            "an answer to a request for code actions",
            |input| match input {
                Input::CodeActions { id: of, answer } if *of == id => Some(answer.clone()),
                _ => None,
            },
        )
    }

    /// Ends the client, waits until the server has exited, and gives everything the server was
    /// sent. The server has to exit when it is told to, or this waits until it is killed.
    pub(super) fn stop(&mut self) -> Vec<Value> {
        let lsp = self.lsp.take().expect("the client is stopped once");
        // Ends the servers like a drop does, but gives them time to end by themselves
        drop(lsp.messages.send(Message::Stop {
            wait: Duration::from_secs(10),
        }));
        // The drop waits for the thread, which is when the servers have exited
        drop(lsp);
        let received = fs::read_to_string(self.folder.join("received")).unwrap();
        received
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// Waits until `found` gives something for what the client has said.
    #[track_caller]
    fn wait<T>(&mut self, what: &str, found: impl Fn(&[Input]) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(found) = found(&self.said) {
                return found;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.answers.recv_timeout(left) {
                Ok(input) => self.said.push(input),
                Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("{what} never came. What did: {:#?}", self.said)
                }
            }
        }
    }

    /// Waits until the server has been sent a message that `is_it`.
    #[track_caller]
    pub(super) fn server_got(&mut self, what: &str, is_it: impl Fn(&Value) -> bool) -> Value {
        self.wait(what, |said| received(said).into_iter().find(&is_it))
    }

    /// The methods of what the server has been sent so far, in order.
    pub(super) fn methods(&self) -> Vec<String> {
        received(&self.said)
            .iter()
            .filter_map(|message| message["method"].as_str().map(str::to_owned))
            .collect()
    }

    /// Waits until the editor is told something that `found` picks.
    #[track_caller]
    pub(super) fn told<T>(&mut self, what: &str, found: impl Fn(&Input) -> Option<T>) -> T {
        self.wait(what, |said| said.iter().find_map(&found))
    }

    #[track_caller]
    pub(super) fn failure(&mut self) -> String {
        self.told("a failure", |input| match input {
            Input::Server {
                state: ServerState::Failed { reason },
                ..
            } => Some(reason.to_string()),
            _ => None,
        })
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        drop(self.lsp.take());
        drop(fs::remove_dir_all(&self.folder));
    }
}

/// The messages in the log of the server, which writes each one it is sent on a line.
fn received(said: &[Input]) -> Vec<Value> {
    said.iter()
        .filter_map(|input| match input {
            Input::ServerLog { text, .. } => Some(text),
            _ => None,
        })
        .flat_map(|text| text.lines())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// Where cargo puts the fake server, which it builds along with the tests.
fn program() -> PathBuf {
    let tests = env::current_exe().unwrap();
    let profile = tests
        .parent()
        .and_then(|deps| deps.parent())
        .expect("a test binary is in `deps`, in the folder of its profile");
    let program = profile.join("examples/fake-lsp");
    assert!(
        program.exists(),
        "no fake server at {}: `cargo test` builds it, unless told to build one target only",
        program.display()
    );
    program
}
