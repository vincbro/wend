//! The language servers. A thread of its own owns them all, so starting one, or one that is
//! slow, never holds up the screen.
//!
//! A server is started for a trusted root the first time a document under it is told, and one
//! process serves every language that lists it there.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;
use wend_core::{
    FilePath,
    actions::Problem,
    completion::Trigger,
    config::{self, Server},
    input::{Failure, Input, Message as InputMessage},
    server::{ServerKey, ServerState},
};

use crate::{
    language::Languages,
    lsp::{
        process::{Heard, Process},
        session::{Ask, Session},
    },
    real_path,
    trust::Trust,
};

#[cfg(test)]
mod fake;
mod framing;
#[cfg(test)]
mod fuzz;
mod location;
mod process;
mod session;
pub(crate) use session::Document;

/// How long the servers have to end by themselves before they are killed.
const SHUTDOWN_WAIT: Duration = Duration::from_millis(500);

enum Message {
    Document {
        path: FilePath,
        document: Document,
    },
    Heard {
        server: usize,
        heard: Heard,
    },
    Close {
        path: FilePath,
    },
    Ask {
        id: u64,
        path: FilePath,
        version: u64,
        ask: Ask,
    },
    Saved {
        path: FilePath,
    },
    Trust {
        folder: Box<Path>,
        trusted: bool,
    },
    /// Ends the servers, killing the ones that are still running after `wait`.
    Stop {
        wait: Duration,
    },
}

/// The handle on the thread of the servers. Dropping it ends them, and waits until they have.
pub(crate) struct Lsp {
    messages: mpsc::Sender<Message>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Lsp {
    pub(crate) fn new(languages: Languages, trust: Trust, input: mpsc::Sender<Input>) -> Self {
        let (messages, waiting) = mpsc::channel();
        let manager = Manager {
            languages,
            input,
            messages: messages.clone(),
            servers: Vec::new(),
            trust,
            documents: BTreeMap::new(),
            unsaid: BTreeSet::new(),
            told: BTreeMap::new(),
        };
        Self {
            messages,
            thread: Some(thread::spawn(move || manager.serve(&waiting))),
        }
    }

    /// Tells the server of `document`'s language what the file at `path` holds, starting it
    /// first when it isn't running. A language with no server is nothing to do, and a root
    /// that isn't trusted waits until it is.
    pub(crate) fn document(&self, path: FilePath, document: Document) {
        // Only fails when the thread panicked, which has been printed
        drop(self.messages.send(Message::Document { path, document }));
    }
}

impl Lsp {
    /// What to call once a file is written, which tells its server it was saved. It is called
    /// from the thread that writes, so it holds nothing of this.
    pub(crate) fn saver(&self) -> impl Fn(&FilePath) + Send + use<> {
        let messages = self.messages.clone();
        move |path: &FilePath| {
            // Only fails once the thread of the servers has ended
            drop(messages.send(Message::Saved { path: path.clone() }));
        }
    }

    /// Asks the server of the document at `path` what it says of byte `at`, in the text of
    /// `version`. The answer is an `Input::Hover` with `id`.
    pub(crate) fn hover(&self, id: u64, path: FilePath, version: u64, at: usize) {
        self.ask(id, path, version, Ask::Hover { at });
    }

    /// Asks the server of the document at `path` what it offers to complete at byte `at`, in the
    /// text of `version`. The answer is an `Input::Completion` with `id`.
    pub(crate) fn completion(
        &self,
        id: u64,
        path: FilePath,
        version: u64,
        at: usize,
        trigger: Trigger,
    ) {
        self.ask(id, path, version, Ask::Completion { at, trigger });
    }

    /// Asks the server of the document at `path` to fill in what it left out of the completion
    /// item `raw`. The answer is an `Input::CompletionResolved` with `id`.
    pub(crate) fn resolve_completion(&self, id: u64, path: FilePath, version: u64, raw: Box<str>) {
        self.ask(id, path, version, Ask::ResolveCompletion { raw });
    }

    /// Asks the server of the document at `path` what it can do about the bytes of `range`, in
    /// the text of `version`, with `problems` being what is wrong there. The answer is an
    /// `Input::CodeActions` with `id`.
    pub(crate) fn code_actions(
        &self,
        id: u64,
        path: FilePath,
        version: u64,
        range: Range<usize>,
        problems: Box<[Problem]>,
    ) {
        self.ask(id, path, version, Ask::CodeActions { range, problems });
    }

    fn ask(&self, id: u64, path: FilePath, version: u64, ask: Ask) {
        drop(self.messages.send(Message::Ask {
            id,
            path,
            version,
            ask,
        }));
    }

    /// Closes the document at `path` on the server that was told of it.
    pub(crate) fn close(&self, path: FilePath) {
        drop(self.messages.send(Message::Close { path }));
    }

    /// Ends the servers like a drop does, but gives them `wait` to end by themselves.
    #[cfg(test)]
    fn stop_within(self, wait: Duration) {
        drop(self.messages.send(Message::Stop { wait }));
    }

    /// Trusts `folder` or stops trusting it. The servers that may now run are started, and the
    /// ones that may no longer are killed.
    pub(crate) fn trust(&self, folder: Box<Path>, trusted: bool) {
        drop(self.messages.send(Message::Trust { folder, trusted }));
    }
}

impl Drop for Lsp {
    fn drop(&mut self) {
        let wait = SHUTDOWN_WAIT;
        drop(self.messages.send(Message::Stop { wait }));
        if let Some(thread) = self.thread.take() {
            drop(thread.join());
        }
    }
}

/// What a server slot is doing.
enum SlotState {
    /// Started and running in a trusted root.
    Running(Box<(Process, Session)>),
    /// Failed to start or exited; not started again for this root.
    Failed,
    /// Killed because its root stopped being trusted; a fresh slot is made if trusted again.
    Revoked,
}

/// A server that was started for a root.
struct Slot {
    name: Box<str>,
    root: Box<Path>,
    state: SlotState,
}

impl Slot {
    fn running_mut(&mut self) -> Option<(&mut Process, &mut Session)> {
        match &mut self.state {
            SlotState::Running(running) => Some((&mut running.0, &mut running.1)),
            SlotState::Failed | SlotState::Revoked => None,
        }
    }

    fn is_running(&self) -> bool {
        matches!(self.state, SlotState::Running(..))
    }

    fn is_revoked(&self) -> bool {
        matches!(self.state, SlotState::Revoked)
    }
}

/// Owns the servers, on its thread.
///
/// After every call: a server's number, which its reader says what it hears with, is its place
/// in `servers`, so none is ever removed, no two that aren't revoked have the same name and
/// root, a server only runs in a trusted root, and the last the editor was told of one that
/// isn't revoked says whether it runs.
struct Manager {
    languages: Languages,
    input: mpsc::Sender<Input>,
    /// For the readers of the servers to say what they hear.
    messages: mpsc::Sender<Message>,
    servers: Vec<Slot>,
    trust: Trust,
    /// The newest of each document that has a server, to tell one that starts later.
    documents: BTreeMap<FilePath, Document>,
    /// The files saved that no server had open, since a file saved under a new name is told to
    /// its server only after.
    unsaid: BTreeSet<FilePath>,
    /// What the editor was last told of each server, so it is only told what changed.
    told: BTreeMap<ServerKey, ServerState>,
}

impl Manager {
    fn serve(mut self, waiting: &mpsc::Receiver<Message>) {
        let mut wait = SHUTDOWN_WAIT;
        for message in waiting {
            match message {
                Message::Document { path, document } => self.sync(&path, document),
                Message::Close { path } => self.close(&path),
                Message::Ask {
                    id,
                    path,
                    version,
                    ask,
                } => self.ask(id, &path, version, ask),
                Message::Saved { path } => self.saved(path),
                Message::Trust { folder, trusted } => self.set_trust(&folder, trusted),
                Message::Heard { server, heard } => self.heard(server, heard),
                Message::Stop { wait: asked } => {
                    wait = asked;
                    break;
                }
            }
        }
        self.stop(waiting, wait);
    }

    fn sync(&mut self, path: &FilePath, document: Document) {
        // A copy shares the tables, and leaves `self` free to start the server
        let languages = self.languages.clone();
        let Some((name, server)) = languages.server_of(&document.language) else {
            self.unsaid.remove(path);
            return;
        };
        let root = location::root(path.as_path(), &server.roots);
        self.documents.insert(path.clone(), document.clone());
        if !self.trust.covers(root) {
            // One that failed before stays failed, since it isn't tried again
            let is_known = self.slot_of(name, root).is_some();
            if !is_known {
                self.tell(name, root, ServerState::Untrusted);
            }
            self.check_invariants();
            return;
        }
        let known = self.slot_of(name, root);
        let index = known.unwrap_or_else(|| {
            let state = match self.start(self.servers.len(), name, server, root) {
                Ok((process, session)) => {
                    self.tell(name, root, session.state());
                    SlotState::Running(Box::new((process, session)))
                }
                Err(reason) => {
                    let reason = reason.into();
                    self.tell(name, root, ServerState::Failed { reason });
                    SlotState::Failed
                }
            };
            self.servers.push(Slot {
                name: name.into(),
                root: root.into(),
                state,
            });
            self.servers.len() - 1
        });
        if let Some((process, session)) = self.servers[index].running_mut() {
            let mut out = Vec::new();
            let uri = location::uri(path.as_path());
            session.sync(uri.clone(), document, &mut out);
            if self.unsaid.remove(path) {
                session.saved(&uri, &mut out);
            }
            send(process, out);
        }
        self.check_invariants();
    }

    /// Tells the server that has the file at `path` open that it was saved.
    fn saved(&mut self, path: FilePath) {
        let uri = location::uri(path.as_path());
        let mut is_said = false;
        for (process, session) in self.servers.iter_mut().filter_map(Slot::running_mut) {
            let mut out = Vec::new();
            is_said |= session.saved(&uri, &mut out);
            send(process, out);
        }
        if !is_said
            && (self.documents.contains_key(&path)
                || self.languages.path_may_have_server(path.as_path()))
        {
            self.unsaid.insert(path);
        }
        self.check_invariants();
    }

    /// The number of the server `name` of `root`, none when it isn't started or was killed.
    fn ask(&mut self, id: u64, path: &FilePath, version: u64, ask: Ask) {
        if let Some(answer) = self.ask_of(id, path, version, ask) {
            drop(self.input.send(answer));
        }
    }

    /// Sends the request to the server of `path`, or gives the answer when there is nothing to
    /// send it to.
    fn ask_of(&mut self, id: u64, path: &FilePath, version: u64, ask: Ask) -> Option<Input> {
        let cannot = |why: &str| Some(ask.unavailable(id, why));
        let Some(document) = self.documents.get(path).cloned() else {
            return cannot("no language server for this file");
        };
        if document.version != version {
            return Some(ask.nothing(id));
        }
        let Some((name, server)) = self.languages.server_of(&document.language) else {
            return cannot("no language server for this file");
        };
        let root = location::root(path.as_path(), &server.roots);
        if !self.trust.covers(root) {
            return cannot("this folder isn't trusted, see :trust");
        }
        let index = self.slot_of(name, root);
        let stopped = format!("{name} isn't running, see :lsp");
        let Some((process, session)) = index.and_then(|index| self.servers[index].running_mut())
        else {
            return cannot(&stopped);
        };
        let mut out = Vec::new();
        let answer = session.ask(id, &location::uri(path.as_path()), &document, ask, &mut out);
        send(process, out);
        answer
    }

    fn slot_of(&self, name: &str, root: &Path) -> Option<usize> {
        self.servers
            .iter()
            .position(|slot| !slot.is_revoked() && &*slot.name == name && *slot.root == *root)
    }

    fn close(&mut self, path: &FilePath) {
        self.documents.remove(path);
        self.unsaid.remove(path);
        for (process, session) in self.servers.iter_mut().filter_map(Slot::running_mut) {
            let mut out = Vec::new();
            session.close(&location::uri(path.as_path()), &mut out);
            send(process, out);
        }
        self.check_invariants();
    }

    fn set_trust(&mut self, folder: &Path, trusted: bool) {
        // The documents whose servers may not be told of them yet
        let waiting: Vec<_> = self
            .documents
            .iter()
            .filter(|(path, document)| !self.is_allowed(path, document))
            .map(|(path, document)| (path.clone(), document.clone()))
            .collect();
        if let Err(err) = self.trust.set(folder, trusted) {
            self.send_failure(Failure::Trust {
                reason: err.to_string().into(),
            });
        }
        let mut revoked = Vec::new();
        for slot in &mut self.servers {
            if !self.trust.covers(&slot.root)
                && let Some((_, session)) = slot.running_mut()
            {
                abandon(session, &slot_stopped(), &self.input);
                slot.state = SlotState::Revoked;
                revoked.push((slot.name.clone(), slot.root.clone()));
            }
        }
        for (name, root) in revoked {
            self.tell(&name, &root, ServerState::Untrusted);
        }
        for (path, document) in waiting {
            self.sync(&path, document);
        }
        self.check_invariants();
    }

    /// Whether the root of the server of `document` is trusted.
    fn is_allowed(&self, path: &FilePath, document: &Document) -> bool {
        self.languages
            .server_of(&document.language)
            .is_some_and(|(_, server)| {
                self.trust
                    .covers(location::root(path.as_path(), &server.roots))
            })
    }

    /// Starts the server `name` as number `index`, saying why when it can't.
    fn start(
        &self,
        index: usize,
        name: &str,
        server: &Server,
        root: &Path,
    ) -> Result<(Process, Session), String> {
        let messages = self.messages.clone();
        let heard = move |heard| {
            let message = Message::Heard {
                server: index,
                heard,
            };
            messages.send(message).is_ok()
        };
        let process = Process::start(&server.command, &server.args, root, heard)
            .map_err(|error| format!("cannot run {}: {error}", server.command))?;
        let mut out = Vec::new();
        let session = Session::new(
            name,
            location::uri(root),
            server.options.as_ref().map(json),
            server.settings.as_ref().map(json).unwrap_or_default(),
            &mut out,
        );
        send(&process, out);
        Ok((process, session))
    }

    fn heard(&mut self, server: usize, heard: Heard) {
        // A log is passed on even from a server that ended, since it may say why
        if let Heard::Log(text) = heard {
            return self.send_log(server, text);
        }
        if let Heard::Message(message) = &heard
            && let Some(text) = session::logged(message)
        {
            return self.send_log(server, text);
        }
        let slot = &mut self.servers[server];
        let SlotState::Running(running) = &mut slot.state else {
            return;
        };
        let (process, session) = &mut **running;
        let mut out = Vec::new();
        let said = match heard {
            Heard::Message(message) => session
                .receive(&message, &mut out)
                .map_err(|err| err.to_string()),
            Heard::Closed if session.is_closing() => return,
            Heard::Closed => Err("it exited".to_owned()),
            Heard::Log(_) => return,
        };
        send(process, out);
        let (name, root) = (slot.name.clone(), slot.root.clone());
        let state = match said {
            Ok(input) => {
                let state = session.state();
                for input in session.take_answers() {
                    drop(self.input.send(input));
                }
                if let Some(input) = input {
                    // The editor is gone when this fails, and nobody is left to hear it
                    drop(self.input.send(resolved(input)));
                }
                state
            }
            Err(reason) => {
                abandon(session, &slot_stopped(), &self.input);
                slot.state = SlotState::Failed;
                ServerState::Failed {
                    reason: reason.into(),
                }
            }
        };
        self.tell(&name, &root, state);
        self.check_invariants();
    }

    fn send_log(&self, server: usize, text: Box<str>) {
        let slot = &self.servers[server];
        let key = ServerKey {
            name: slot.name.clone(),
            root: slot.root.clone(),
        };
        // The editor is gone when this fails, and nobody is left to hear it
        drop(self.input.send(Input::ServerLog { key, text }));
    }

    /// Asks every server to end, and kills the ones that haven't after a short wait.
    fn stop(mut self, waiting: &mpsc::Receiver<Message>, wait: Duration) {
        for (process, session) in self.servers.iter_mut().filter_map(Slot::running_mut) {
            let mut out = Vec::new();
            session.shutdown(&mut out);
            send(process, out);
        }
        let deadline = Instant::now() + wait;
        while self.is_any_running() && Instant::now() < deadline {
            // Short, since a server's output may end before its process does
            if let Ok(Message::Heard { server, heard }) =
                waiting.recv_timeout(Duration::from_millis(10))
            {
                self.heard(server, heard);
            }
        }
        // Dropping the rest kills them
    }

    fn is_any_running(&mut self) -> bool {
        self.servers
            .iter_mut()
            .filter_map(Slot::running_mut)
            .any(|(process, _)| !process.has_exited())
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (index, slot) in self.servers.iter().enumerate() {
            assert!(
                !slot.is_running() || self.trust.covers(&slot.root),
                "a server only runs in a trusted root"
            );
            assert!(
                slot.is_revoked()
                    || !self.servers[..index].iter().any(|other| !other.is_revoked()
                        && other.name == slot.name
                        && other.root == slot.root),
                "one server is started for a name and a root"
            );
            let key = ServerKey {
                name: slot.name.clone(),
                root: slot.root.clone(),
            };
            assert!(
                slot.is_revoked()
                    || self.told.get(&key).map(ServerState::is_running) == Some(slot.is_running()),
                "the editor was last told whether the server runs"
            );
        }
    }

    /// Tells the editor what the server `name` of `root` is doing, if that is news.
    fn tell(&mut self, name: &str, root: &Path, state: ServerState) {
        let key = ServerKey {
            name: name.into(),
            root: root.into(),
        };
        if self.told.get(&key) == Some(&state) {
            return;
        }
        self.told.insert(key.clone(), state.clone());
        // The editor is gone when this fails, and nobody is left to hear it
        drop(self.input.send(Input::Server { key, state }));
    }

    fn send_failure(&self, failure: Failure) {
        // The editor is gone when this fails, and nobody is left to hear it
        drop(
            self.input
                .send(Input::Message(InputMessage::Failed(failure))),
        );
    }
}

/// What a server says, with the file it names resolved, since a server may name one by a link.
/// A path that can't be resolved stays as the server said it.
fn slot_stopped() -> String {
    "the language server stopped before it answered, see :lsp".to_owned()
}

/// Answers what `session` was asked and will now never answer, since it is given up on.
fn abandon(session: &mut Session, why: &str, input: &mpsc::Sender<Input>) {
    for answer in session.abandon(why) {
        drop(input.send(answer));
    }
}

fn resolved(mut input: Input) -> Input {
    if let Input::Diagnostics { path, .. } = &mut input
        && let Ok(real) = real_path::resolve(path.as_path())
    {
        *path = real;
    }
    input
}

fn send(process: &Process, out: Vec<Value>) {
    for message in out {
        process.send(message);
    }
}

/// A value of the config as the server is sent it.
fn json(value: &config::Value) -> Value {
    use config::Value as Config;

    match value {
        Config::Boolean(value) => (*value).into(),
        Config::Integer(value) => (*value).into(),
        Config::Float(value) => (*value).into(),
        Config::String(value) => (**value).into(),
        Config::Array(values) => values.iter().map(json).collect(),
        Config::Table(table) => table
            .iter()
            .map(|(key, value)| (key.to_string(), json(value)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::symlink};

    use serde_json::json;
    use wend_core::{
        Rope,
        actions::{ActionsAnswer, Change},
        completion::CompletionAnswer,
        config::Config,
        diagnostics::Unit,
        input::HoverAnswer,
    };

    use super::{fake::Client, *};
    use crate::files::testing::folder;

    /// The handle with one server, `script` run by `sh`, for the language `x`.
    fn start(script: &str) -> (Lsp, mpsc::Receiver<Input>) {
        let config = format!(
            "[servers.fake]\ncommand = \"sh\"\nargs = [\"-c\", '''{script}''']\n\
             [languages.x]\nendings = [\".x\"]\nservers = [\"fake\"]\n"
        );
        let grammars = Config::parse(&config).unwrap().grammars;
        let languages = Languages::new(&config, grammars, None).unwrap();
        let (input, answers) = mpsc::channel();
        (Lsp::new(languages, everything(), input), answers)
    }

    /// Trust in every folder.
    fn everything() -> Trust {
        let mut trust = Trust::default();
        trust.set(Path::new("/"), true).unwrap();
        trust
    }

    fn file(path: &Path) -> FilePath {
        FilePath::new(path).unwrap()
    }

    fn document() -> Document {
        Document {
            language: "x".into(),
            version: 1,
            rope: Rope::from("the text"),
        }
    }

    /// The next thing said that isn't of a server that is fine or waits.
    fn next(answers: &mpsc::Receiver<Input>) -> Input {
        loop {
            let input = answers
                .recv_timeout(Duration::from_secs(10))
                .expect("something more is said");
            if !matches!(&input, Input::Server { state, .. }
                if !matches!(state, ServerState::Failed { .. }))
            {
                return input;
            }
        }
    }

    fn reason(answers: &mpsc::Receiver<Input>) -> String {
        match next(answers) {
            Input::Server {
                state: ServerState::Failed { reason },
                ..
            } => reason.into(),
            other => panic!("no failure of a server: {other:?}"),
        }
    }

    #[test]
    fn what_a_server_says_of_a_place_comes_back() {
        let says = json!({"reply": {"contents": {"kind": "plaintext", "value": "a number"}}});
        let rules = vec![json!({"on": "textDocument/hover", "do": [says]})];
        let mut client = Client::new("hover", &json!({"hoverProvider": true}), rules);
        client.document(1, "one\ntwo");
        client.server_got("the file", |message| {
            message["method"] == "textDocument/didOpen"
        });

        client.hover(7, 1, 5);

        let docs = HoverAnswer::Docs {
            text: "a number".into(),
            is_markdown: false,
        };
        assert_eq!(client.hovered(7), docs);
        let asked = client.server_got("the request", |message| {
            message["method"] == "textDocument/hover"
        });
        assert_eq!(
            asked["params"]["position"],
            json!({"line": 1, "character": 1})
        );
    }

    #[test]
    fn a_server_is_told_it_may_answer_in_markdown() {
        let mut client = Client::new("hover-markdown", &json!({}), vec![]);
        client.document(1, "one");

        let asked = client.server_got("initialize", |message| message["method"] == "initialize");

        let formats = &asked["params"]["capabilities"]["textDocument"]["hover"]["contentFormat"];
        assert_eq!(formats, &json!(["markdown", "plaintext"]));
    }

    #[test]
    fn docs_asked_while_the_server_starts_are_asked_of_it_once_it_has() {
        let says = json!({"reply": {"contents": {"kind": "plaintext", "value": "a number"}}});
        let slow = json!({"on": "initialize", "do": [{"sleep": 400}]});
        let rules = vec![slow, json!({"on": "textDocument/hover", "do": [says]})];
        let mut client = Client::new("hover-slow", &json!({"hoverProvider": true}), rules);
        client.document(1, "one\ntwo");

        client.hover(7, 1, 5);

        let docs = HoverAnswer::Docs {
            text: "a number".into(),
            is_markdown: false,
        };
        assert_eq!(client.hovered(7), docs, "the answer waited for the server");
    }

    #[test]
    fn what_a_server_offers_to_do_comes_back_as_edits_of_bytes() {
        let offered = json!({"reply": [{
            "title": "Shout",
            "kind": "quickfix",
            "edit": {"changes": {"$FILE": [{
                "range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 3}},
                "newText": "TWO",
            }]}},
        }]});
        let rules = vec![json!({"on": "textDocument/codeAction", "do": [offered]})];
        let mut client = Client::new("actions", &json!({"codeActionProvider": true}), rules);
        client.document(1, "one\ntwo");
        client.server_got("the file", |message| {
            message["method"] == "textDocument/didOpen"
        });

        client.code_actions(7, 1, 5..6);

        let ActionsAnswer::Actions(actions) = client.acted(7) else {
            panic!("it offers one");
        };
        assert_eq!(&*actions[0].title, "Shout");
        assert!(
            matches!(&actions[0].change, Change::Edits(edits) if edits.len() == 1),
            "{:?}",
            actions[0].change
        );
        let asked = client.server_got("the request", |message| {
            message["method"] == "textDocument/codeAction"
        });
        assert_eq!(
            asked["params"]["range"],
            json!({"start": {"line": 1, "character": 1}, "end": {"line": 1, "character": 2}})
        );
    }

    #[test]
    fn what_a_server_offers_to_complete_comes_back_as_items_of_bytes() {
        let offered = json!({"reply": {"isIncomplete": false, "items": [
            {"label": "push", "detail": "fn(&mut self)"},
        ]}});
        let rules = vec![json!({"on": "textDocument/completion", "do": [offered]})];
        let provider = json!({"completionProvider": {"triggerCharacters": ["."]}});
        let mut client = Client::new("complete", &provider, rules);
        client.document(1, "v.pu");
        client.server_got("the file", |message| {
            message["method"] == "textDocument/didOpen"
        });

        client.complete(3, 1, 4, Trigger::Typed('.'));

        let CompletionAnswer::Items { items, .. } = client.completed(3) else {
            panic!("it offers one");
        };
        assert_eq!(
            items[0].edit.range,
            2..4,
            "the name typed is what it replaces"
        );
        let asked = client.server_got("the request", |message| {
            message["method"] == "textDocument/completion"
        });
        assert_eq!(asked["params"]["context"]["triggerKind"], 2);
        assert_eq!(asked["params"]["context"]["triggerCharacter"], ".");
    }

    #[test]
    fn a_character_the_server_does_not_trigger_on_is_answered_with_nothing_offered() {
        let mut client = Client::new("no-trigger", &json!({"completionProvider": {}}), vec![]);
        client.document(1, "v(");
        client.server_got("the file", |message| {
            message["method"] == "textDocument/didOpen"
        });

        client.complete(1, 1, 2, Trigger::Typed('('));

        assert_eq!(client.completed(1), CompletionAnswer::Nothing);
        let received = client.stop();
        assert!(
            received
                .iter()
                .all(|message| message["method"] != "textDocument/completion"),
            "it was not asked"
        );
    }

    #[test]
    fn a_server_that_cannot_act_is_not_asked() {
        let mut client = Client::new("no-actions", &json!({"hoverProvider": true}), vec![]);
        client.document(1, "one");
        client.server_got("the file", |message| {
            message["method"] == "textDocument/didOpen"
        });

        client.code_actions(1, 1, 0..0);

        assert_eq!(
            client.acted(1),
            ActionsAnswer::Unavailable("fake has no code actions to give".into())
        );
        let received = client.stop();
        assert!(
            received
                .iter()
                .all(|message| message["method"] != "textDocument/codeAction"),
            "nothing was sent"
        );
    }

    #[test]
    fn a_server_is_told_the_actions_it_may_offer() {
        let mut client = Client::new("actions-caps", &json!({}), vec![]);
        client.document(1, "one");

        let asked = client.server_got("initialize", |message| message["method"] == "initialize");

        let actions = &asked["params"]["capabilities"]["textDocument"]["codeAction"];
        assert_eq!(actions["isPreferredSupport"], true);
        assert_eq!(actions["disabledSupport"], true);
        assert!(
            actions["codeActionLiteralSupport"]["codeActionKind"]["valueSet"]
                .as_array()
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "quickfix")),
            "it says it reads actions that are literals, not only commands"
        );
    }

    #[test]
    fn actions_asked_while_the_server_dies_are_answered() {
        let dies = json!({"on": "initialize", "do": [{"sleep": 200}, {"exit": 1}]});
        let mut client = Client::new(
            "actions-dies",
            &json!({"codeActionProvider": true}),
            vec![dies],
        );
        client.document(1, "one");

        client.code_actions(1, 1, 0..0);

        assert_eq!(
            client.acted(1),
            ActionsAnswer::Unavailable(
                "the language server stopped before it answered, see :lsp".into()
            )
        );
    }

    #[test]
    fn docs_asked_while_the_server_starts_are_answered_if_it_never_has() {
        let dies = json!({"on": "initialize", "do": [{"sleep": 200}, {"exit": 1}]});
        let mut client = Client::new("hover-dies", &json!({"hoverProvider": true}), vec![dies]);
        client.document(1, "one");

        client.hover(1, 1, 0);

        assert_eq!(
            client.hovered(1),
            HoverAnswer::Unavailable(
                "the language server stopped before it answered, see :lsp".into()
            )
        );
    }

    #[test]
    fn docs_asked_while_the_server_starts_of_one_that_cannot_give_them_are_answered_then() {
        let slow = json!({"on": "initialize", "do": [{"sleep": 200}]});
        let mut client = Client::new("hover-slow-none", &json!({}), vec![slow]);
        client.document(1, "one");

        client.hover(1, 1, 0);

        assert_eq!(
            client.hovered(1),
            HoverAnswer::Unavailable("fake has no docs to give".into())
        );
    }

    #[test]
    fn a_server_without_hover_is_not_asked() {
        let mut client = Client::new("no-hover", &json!({}), vec![]);
        client.document(1, "one");
        client.server_got("the file", |message| {
            message["method"] == "textDocument/didOpen"
        });

        client.hover(1, 1, 0);

        assert_eq!(
            client.hovered(1),
            HoverAnswer::Unavailable("fake has no docs to give".into())
        );
    }

    #[test]
    fn a_server_that_exits_before_it_answers_still_answers_the_editor() {
        let rules = vec![json!({"on": "textDocument/hover", "do": [{"exit": 1}]})];
        let mut client = Client::new("hover-exit", &json!({"hoverProvider": true}), rules);
        client.document(1, "one");
        client.server_got("the file", |message| {
            message["method"] == "textDocument/didOpen"
        });

        client.hover(1, 1, 0);

        assert_eq!(
            client.hovered(1),
            HoverAnswer::Unavailable(
                "the language server stopped before it answered, see :lsp".into()
            )
        );
    }

    #[test]
    fn a_server_that_loses_its_trust_before_it_answers_still_answers_the_editor() {
        let mut client = Client::new("hover-revoked", &json!({"hoverProvider": true}), vec![]);
        client.document(1, "one");
        client.server_got("the file", |message| {
            message["method"] == "textDocument/didOpen"
        });
        client.hover(1, 1, 0);
        client.server_got("the request", |message| {
            message["method"] == "textDocument/hover"
        });

        client.distrust();

        assert_eq!(
            client.hovered(1),
            HoverAnswer::Unavailable(
                "the language server stopped before it answered, see :lsp".into()
            )
        );
    }

    #[test]
    fn a_file_no_server_was_told_of_is_answered() {
        let mut client = Client::new("hover-unknown", &json!({}), vec![]);

        client.hover(1, 1, 0);

        assert_eq!(
            client.hovered(1),
            HoverAnswer::Unavailable("no language server for this file".into())
        );
    }

    #[test]
    fn a_server_that_exits_is_said_once_and_not_started_again() {
        let folder = folder("lsp-exit");
        let (lsp, answers) = start("exit 1");
        let path = file(&folder.join("a.x"));

        lsp.document(path.clone(), document());
        assert_eq!(reason(&answers), "it exited");
        lsp.document(path, document());

        assert!(answers.recv_timeout(Duration::from_millis(300)).is_err());
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn nothing_starts_until_the_root_is_trusted() {
        let config = "[servers.gone]\ncommand = \"wend-no-such-server\"\n\
                      [languages.x]\nservers = [\"gone\"]\n";
        let grammars = Config::parse(config).unwrap().grammars;
        let (input, answers) = mpsc::channel();
        let languages = Languages::new(config, grammars, None).unwrap();
        let lsp = Lsp::new(languages, Trust::default(), input);

        lsp.document(file(Path::new("/p/a.x")), document());
        assert!(
            matches!(
                answers.recv_timeout(Duration::from_secs(10)),
                Ok(Input::Server {
                    state: ServerState::Untrusted,
                    ..
                })
            ),
            "said to wait"
        );
        assert!(
            answers.recv_timeout(Duration::from_millis(300)).is_err(),
            "not even tried"
        );
        lsp.trust(Path::new("/p").into(), true);

        assert!(
            reason(&answers).starts_with("cannot run"),
            "the document that waited starts it"
        );
    }

    #[test]
    fn a_server_that_is_not_installed_is_said() {
        let config = "[servers.gone]\ncommand = \"wend-no-such-server\"\n\
                      [languages.x]\nservers = [\"gone\"]\n";
        let grammars = Config::parse(config).unwrap().grammars;
        let (input, answers) = mpsc::channel();
        let languages = Languages::new(config, grammars, None).unwrap();
        let lsp = Lsp::new(languages, everything(), input);

        lsp.document(file(Path::new("/a.x")), document());

        assert!(reason(&answers).starts_with("cannot run wend-no-such-server"));
    }

    #[test]
    fn a_server_that_refuses_to_start_is_said() {
        let folder = folder("lsp-refused");
        let body = r#"{"id":1,"error":{"message":"no"}}"#;
        let (lsp, answers) = start(&format!(
            "printf \"Content-Length: {}\\r\\n\\r\\n%s\" '{body}'; sleep 30",
            body.len()
        ));

        lsp.document(file(&folder.join("a.x")), document());

        assert_eq!(reason(&answers), "it refused to start: no");
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn the_log_of_a_server_that_exits_at_once_reaches_the_editor() {
        let folder = folder("lsp-log");
        let body = r#"{"method":"window/logMessage","params":{"type":3,"message":"asked"}}"#;
        // It writes and exits at once, so its error output may be read after it is known to be gone
        let (lsp, answers) = start(&format!(
            "echo oops >&2; printf \"Content-Length: {}\\r\\n\\r\\n%s\" '{body}'",
            body.len()
        ));

        lsp.document(file(&folder.join("a.x")), document());

        let mut logged = String::new();
        while !(logged.contains("asked") && logged.contains("oops")) {
            let input = answers
                .recv_timeout(Duration::from_secs(10))
                .expect("both are logged");
            if let Input::ServerLog { key, text } = input {
                assert_eq!(&*key.name, "fake");
                logged.push_str(&text);
            }
        }
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn a_server_is_told_that_a_file_it_has_open_was_saved() {
        let folder = folder("lsp-saved");
        let received = folder.join("received");
        let body = r#"{"id":1,"result":{"capabilities":{}}}"#;
        let (lsp, _answers) = start(&format!(
            "printf \"Content-Length: {}\\r\\n\\r\\n%s\" '{body}'; exec 3>&1; exec cat > {}",
            body.len(),
            received.display()
        ));
        // The server keeps its output open while it writes down what it is sent, or it is taken
        // to have ended
        let path = file(&folder.join("a.x"));
        let new = file(&folder.join("new.x"));
        let saved = lsp.saver();

        lsp.document(path.clone(), document());
        // Until the server is running, a save is nothing to tell it
        let said = |what: &str| {
            fs::read_to_string(&received)
                .unwrap_or_default()
                .matches(what)
                .count()
        };
        let wait = |what: &str, count| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while said(what) < count {
                assert!(Instant::now() < deadline, "{what} is sent");
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait("textDocument/didOpen", 1);
        saved(&path);
        wait("textDocument/didSave", 1);

        // Saved under a new name, and opened after
        saved(&new);
        lsp.document(new, document());
        wait("textDocument/didSave", 2);

        drop(lsp);
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn what_a_server_publishes_reaches_the_editor() {
        let folder = folder("lsp-published");
        let said = |body: &str| format!("Content-Length: {}\\r\\n\\r\\n{body}", body.len());
        let answer = said(r#"{"id":1,"result":{"capabilities":{}}}"#);
        let published = said(
            r#"{"method":"textDocument/publishDiagnostics","params":{"uri":"file:///p/a.x","diagnostics":[]}}"#,
        );
        // The list comes after the answer, as a server that is running sends it
        let (lsp, answers) = start(&format!("printf '{answer}{published}'; sleep 30"));

        lsp.document(file(&folder.join("a.x")), document());

        match next(&answers) {
            Input::Diagnostics { path, server, .. } => {
                assert_eq!((path, &*server), (file(Path::new("/p/a.x")), "fake"));
            }
            other => panic!("no diagnostics: {other:?}"),
        }
        drop(lsp);
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn a_file_a_server_names_by_a_link_reaches_the_editor_resolved() {
        let folder = folder("lsp-linked");
        let real = folder.join("real.x");
        let link = folder.join("link.x");
        fs::write(&real, "").unwrap();
        symlink(&real, &link).unwrap();
        let said = |body: &str| format!("Content-Length: {}\\r\\n\\r\\n{body}", body.len());
        let answer = said(r#"{"id":1,"result":{"capabilities":{}}}"#);
        let published = said(&format!(
            r#"{{"method":"textDocument/publishDiagnostics","params":{{"uri":"file://{}","diagnostics":[]}}}}"#,
            link.display()
        ));
        let (lsp, answers) = start(&format!("printf '{answer}{published}'; sleep 30"));

        lsp.document(file(&folder.join("a.x")), document());

        match next(&answers) {
            Input::Diagnostics { path, .. } => {
                assert_eq!(path.as_path(), fs::canonicalize(&real).unwrap());
            }
            other => panic!("no diagnostics: {other:?}"),
        }
        drop(lsp);
        drop(fs::remove_dir_all(folder));
    }

    fn is(method: &str) -> impl Fn(&Value) -> bool {
        move |message| message["method"] == method
    }

    /// A rule for the fake server: when it is opened a document, it publishes one error.
    fn publishes_on_open(before: &[Value]) -> Value {
        let range =
            json!({"start": {"line": 0, "character": 4}, "end": {"line": 0, "character": 8}});
        let published = json!({"method": "textDocument/publishDiagnostics", "params": {
            "uri": "file:///p/a.x",
            "version": 3,
            "diagnostics": [{"range": range, "message": "wrong"}],
        }});
        let mut actions = before.to_vec();
        actions.push(json!({"send": published}));
        json!({"on": "textDocument/didOpen", "do": actions})
    }

    #[test]
    fn a_server_is_initialized_before_it_is_given_a_document() {
        let mut client = Client::new("lsp-order", &json!({}), vec![]);

        client.document(1, "the text");
        client.server_got("the document", is("textDocument/didOpen"));

        assert_eq!(
            client.methods(),
            ["initialize", "initialized", "textDocument/didOpen"]
        );
    }

    #[test]
    fn a_server_is_given_the_text_and_the_version_of_a_document() {
        let mut client = Client::new("lsp-opened", &json!({}), vec![]);

        client.document(7, "the text");

        let opened = client.server_got("the document", is("textDocument/didOpen"));
        assert_eq!(opened["params"]["textDocument"]["text"], "the text");
        assert_eq!(opened["params"]["textDocument"]["version"], 7);
    }

    #[test]
    fn an_edit_reaches_a_running_server_as_the_whole_new_text() {
        let mut client = Client::new("lsp-edited", &json!({}), vec![]);

        client.document(1, "before");
        client.server_got("the document", is("textDocument/didOpen"));
        client.document(2, "after");

        let changed = client.server_got("the edit", is("textDocument/didChange"));
        assert_eq!(changed["params"]["textDocument"]["version"], 2);
        assert_eq!(
            changed["params"]["contentChanges"],
            json!([{"text": "after"}])
        );
    }

    #[test]
    fn what_a_server_finds_comes_back_in_the_unit_it_picked() {
        let rule = publishes_on_open(&[]);
        let capabilities = json!({"positionEncoding": "utf-8"});
        let mut client = Client::new("lsp-unit", &capabilities, vec![rule]);

        client.document(3, "the text");

        let (version, unit, messages) = client.told("the diagnostics", |input| match input {
            Input::Diagnostics {
                version,
                unit,
                items,
                ..
            } => Some((
                *version,
                *unit,
                items
                    .iter()
                    .map(|item| item.message.to_string())
                    .collect::<Vec<_>>(),
            )),
            _ => None,
        });
        assert_eq!(
            (version, unit, messages),
            (Some(3), Unit::Utf8, vec!["wrong".to_owned()])
        );
    }

    #[test]
    fn a_server_that_prints_between_its_messages_is_still_heard() {
        let print = json!({"print": "warning: not a message\nno line break"});
        let rule = publishes_on_open(&[print]);
        let mut client = Client::new("lsp-stray", &json!({}), vec![rule]);

        client.document(3, "the text");

        client.told("the diagnostics", |input| {
            matches!(input, Input::Diagnostics { .. }).then_some(())
        });
    }

    #[test]
    fn a_server_that_crashes_while_it_runs_is_said_to_have_failed() {
        let rule = json!({"on": "textDocument/didChange", "do": [{"exit": 1}]});
        let mut client = Client::new("lsp-crash", &json!({}), vec![rule]);

        client.document(1, "before");
        client.server_got("the document", is("textDocument/didOpen"));
        client.document(2, "after");

        assert_eq!(client.failure(), "it exited");
    }

    #[test]
    fn a_registration_the_client_has_no_use_for_is_accepted() {
        let ask = json!({"id": "r", "method": "client/registerCapability",
            "params": {"registrations": []}});
        let rule = json!({"on": "initialized", "do": [{"send": ask}]});
        let mut client = Client::new("lsp-register", &json!({}), vec![rule]);

        client.document(1, "the text");

        let answer = client.server_got("an answer", |message| message["id"] == "r");
        assert_eq!(answer, json!({"jsonrpc": "2.0", "id": "r", "result": null}));
    }

    #[test]
    fn a_method_the_client_does_not_have_is_answered_with_an_error() {
        let ask = json!({"id": "e", "method": "workspace/applyEdit", "params": {}});
        let rule = json!({"on": "initialized", "do": [{"send": ask}]});
        let mut client = Client::new("lsp-unknown", &json!({}), vec![rule]);

        client.document(1, "the text");

        let answer = client.server_got("an answer", |message| message["id"] == "e");
        assert_eq!(answer["error"]["code"], -32601);
    }

    #[test]
    fn a_request_from_a_server_that_is_shutting_down_is_answered() {
        let ask = json!({"id": "late", "method": "client/registerCapability",
            "params": {"registrations": []}});
        let rules = vec![
            json!({"on": "shutdown", "do": [{"send": ask}, {"reply": null}]}),
            json!({"on": "exit", "do": [{"exit": 0}]}),
        ];
        let mut client = Client::new("lsp-late", &json!({}), rules);

        client.document(1, "the text");
        client.server_got("the document", is("textDocument/didOpen"));

        let received = client.stop();
        assert!(
            received.contains(&json!({"jsonrpc": "2.0", "id": "late", "result": null})),
            "answered before it was told to exit: {received:#?}"
        );
    }

    #[test]
    fn a_server_is_told_to_exit_once_it_has_answered_the_shutdown() {
        let rules = vec![
            json!({"on": "shutdown", "do": [{"reply": null}]}),
            json!({"on": "exit", "do": [{"exit": 0}]}),
        ];
        let mut client = Client::new("lsp-goodbye", &json!({}), rules);

        client.document(1, "the text");
        client.server_got("the document", is("textDocument/didOpen"));

        let received = client.stop();
        let methods: Vec<_> = received.iter().map(|message| &message["method"]).collect();
        assert_eq!(methods[3..], ["shutdown", "exit"]);
    }

    /// The next state said of a server.
    fn state(answers: &mpsc::Receiver<Input>) -> ServerState {
        match answers.recv_timeout(Duration::from_secs(10)) {
            Ok(Input::Server { state, .. }) => state,
            other => panic!("no state of a server: {other:?}"),
        }
    }

    #[test]
    fn a_server_is_said_to_start_be_ready_be_busy_and_lose_its_trust() {
        let folder = folder("lsp-states");
        let said = |body: &str| format!("Content-Length: {}\\r\\n\\r\\n{body}", body.len());
        let answer = said(r#"{"id":1,"result":{"capabilities":{}}}"#);
        let begun = said(
            r#"{"method":"$/progress","params":{"token":1,"value":{"kind":"begin","title":"indexing"}}}"#,
        );
        let (lsp, answers) = start(&format!("printf '{answer}{begun}'; sleep 30"));

        lsp.document(file(&folder.join("a.x")), document());

        assert_eq!(state(&answers), ServerState::Starting);
        assert_eq!(state(&answers), ServerState::Ready);
        let busy = ServerState::Busy {
            task: "indexing".into(),
            percent: None,
        };
        assert_eq!(state(&answers), busy);
        lsp.trust(Path::new("/").into(), false);
        assert_eq!(state(&answers), ServerState::Untrusted);
        drop(lsp);
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn a_server_gets_the_text_after_it_answers_and_is_killed_when_it_stays() {
        let folder = folder("lsp-text");
        let log = folder.join("log");
        let body = r#"{"id":1,"result":{"capabilities":{}}}"#;
        // Answers `initialize`, keeps what it is sent, and never ends
        let script = format!(
            "printf \"Content-Length: {}\\r\\n\\r\\n%s\" '{body}'; cat > {}; sleep 30",
            body.len(),
            log.display()
        );
        let (lsp, answers) = start(&script);

        lsp.document(file(&folder.join("a.x")), document());
        let deadline = Instant::now() + Duration::from_secs(10);
        while !fs::read_to_string(&log).is_ok_and(|said| said.contains("the text")) {
            assert!(Instant::now() < deadline, "the text never came");
            thread::sleep(Duration::from_millis(10));
        }
        let stopping = Instant::now();
        drop(lsp);

        assert!(
            stopping.elapsed() < Duration::from_secs(10),
            "not waited for"
        );
        let is_failure = |input| {
            matches!(
                input,
                Input::Server {
                    state: ServerState::Failed { .. },
                    ..
                }
            )
        };
        assert!(!answers.try_iter().any(is_failure), "a stop is no failure");
        drop(fs::remove_dir_all(folder));
    }
}
