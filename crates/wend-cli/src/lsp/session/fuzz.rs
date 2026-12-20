use std::collections::BTreeMap;

use proptest::prelude::*;
use serde_json::{Value, json};
use wend_core::{Rope, completion::Trigger, input::Input};

use super::{Ask, Document, INITIALIZE_ID, SHUTDOWN_ID, Session};

#[derive(Debug, Clone)]
enum Call {
    Sync(u8, String),
    Close(u8),
    Save(u8),
    Answer(u64, bool),
    Request(String),
    Publish(String),
    Progress(u8, u8),
    Shutdown,
    Hover(u8),
    Actions(u8),
    Completion(u8),
    ResolveCompletion(u8),
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        4 => (0..3_u8, "\\PC{0,6}").prop_map(|(file, text)| Call::Sync(file, text)),
        1 => (0..3_u8).prop_map(Call::Close),
        1 => (0..3_u8).prop_map(Call::Save),
        2 => (0..7_u64, any::<bool>()).prop_map(|(id, fails)| Call::Answer(id, fails)),
        1 => prop_oneof!["workspace/configuration", "client/registerCapability", "\\PC{0,8}"]
            .prop_map(Call::Request),
        1 => prop_oneof!["file:///p/[0-9a-f%]{0,6}", "\\PC{0,8}"].prop_map(Call::Publish),
        2 => (0..3_u8, 0..3_u8).prop_map(|(token, kind)| Call::Progress(token, kind)),
        1 => Just(Call::Shutdown),
        3 => (0..3_u8).prop_map(Call::Hover),
        2 => (0..3_u8).prop_map(Call::Actions),
        2 => (0..3_u8).prop_map(Call::Completion),
        2 => (0..3_u8).prop_map(Call::ResolveCompletion),
    ]
}

/// What a server would know from what it was sent.
#[derive(Debug, Default)]
struct Server {
    initialized: bool,
    shut_down: bool,
    documents: BTreeMap<String, (i64, String)>,
}

impl Server {
    fn take(&mut self, message: &Value) {
        let params = &message["params"];
        let uri = params["textDocument"]["uri"].as_str().unwrap_or_default();
        match message["method"].as_str() {
            Some("initialized") => self.initialized = true,
            Some("shutdown") => self.shut_down = true,
            Some("textDocument/didOpen") => {
                assert!(self.initialized && !self.shut_down, "only while it runs");
                let document = &params["textDocument"];
                let now = (
                    document["version"].as_i64().unwrap(),
                    document["text"].as_str().unwrap().to_owned(),
                );
                assert!(
                    self.documents.insert(uri.to_owned(), now).is_none(),
                    "a document is opened once"
                );
            }
            Some("textDocument/didSave") => {
                assert!(self.initialized && !self.shut_down, "only while it runs");
                assert!(self.documents.contains_key(uri), "saved after opened");
            }
            Some("textDocument/didClose") => {
                assert!(self.initialized && !self.shut_down, "only while it runs");
                assert!(self.documents.remove(uri).is_some(), "closed after opened");
            }
            Some("textDocument/didChange") => {
                assert!(self.initialized && !self.shut_down, "only while it runs");
                let version = params["textDocument"]["version"].as_i64().unwrap();
                let text = params["contentChanges"][0]["text"].as_str().unwrap();
                let known = self.documents.get_mut(uri).expect("changed after opened");
                assert!(version > known.0, "versions rise");
                *known = (version, text.to_owned());
            }
            _ => {}
        }
    }
}

proptest! {
    #[test]
    fn a_server_is_told_in_order_and_has_the_newest_text(calls in prop::collection::vec(call(), 0..40)) {
        let mut out = vec![];
        let root = "file:///p".parse().unwrap();
        let mut session = Session::new("s", root, None, json!({"a": 1}), &mut out);
        let mut server = Server::default();
        let mut model = BTreeMap::new();
        let mut asked = vec![];
        let mut answered = vec![];

        for (version, call) in (1..).zip(calls) {
            match call {
                Call::Sync(file, text) => {
                    let uri = format!("file:///p/{file}");
                    let document = Document {
                        language: "x".into(),
                        version,
                        rope: Rope::from(text.as_str()),
                    };
                    if !session.is_closing() {
                        model.insert(uri.clone(), (i64::try_from(version).unwrap(), text));
                    }
                    session.sync(uri.parse().unwrap(), document, &mut out);
                }
                Call::Close(file) => {
                    let uri = format!("file:///p/{file}");
                    if !session.is_closing() {
                        model.remove(&uri);
                    }
                    session.close(&uri.parse().unwrap(), &mut out);
                }
                Call::Save(file) => {
                    let uri = format!("file:///p/{file}");
                    session.saved(&uri.parse().unwrap(), &mut out);
                }
                Call::Answer(id, fails) => {
                    let answer = if fails {
                        json!({"id": id, "error": {"message": "no"}})
                    } else {
                        json!({"id": id, "result": {"capabilities": {
                            "hoverProvider": true,
                            "codeActionProvider": true,
                            "completionProvider": {"resolveProvider": true},
                        }}})
                    };
                    let received = session.receive(&answer, &mut out);
                    if let Ok(Some(
                        Input::Hover { id, .. }
                        | Input::CodeActions { id, .. }
                        | Input::Completion { id, .. }
                        | Input::CompletionResolved { id, .. },
                    )) = &received
                    {
                        answered.push(*id);
                    }
                    let refused = received.is_err();
                    prop_assert!(!refused || (id == INITIALIZE_ID && fails));
                    prop_assert!(id != SHUTDOWN_ID || !refused);
                }
                Call::Request(method) => {
                    let before = out.len();
                    let request = json!({"id": 9, "method": method, "params": {}});
                    session.receive(&request, &mut out).unwrap();
                    prop_assert_eq!(out.len(), before + 1, "every request is answered");
                }
                Call::Publish(uri) => {
                    let message = json!({
                        "method": "textDocument/publishDiagnostics",
                        "params": {"uri": uri, "diagnostics": []},
                    });
                    let said = session.receive(&message, &mut out).unwrap();
                    prop_assert!(
                        said.is_none() || server.initialized && !session.is_closing(),
                        "only a running server is listened to"
                    );
                }
                Call::Progress(token, kind) => {
                    let kind = ["begin", "report", "end"][usize::from(kind)];
                    let message = json!({
                        "method": "$/progress",
                        "params": {"token": token, "value": {"kind": kind, "title": "t"}},
                    });
                    session.receive(&message, &mut out).unwrap();
                }
                Call::Shutdown => session.shutdown(&mut out),
                Call::Hover(file) => {
                    let uri = format!("file:///p/{file}").parse().unwrap();
                    let document = Document {
                        language: "x".into(),
                        version,
                        rope: Rope::new(),
                    };
                    asked.push(version);
                    if session
                        .ask(version, &uri, &document, Ask::Hover { at: 0 }, &mut out)
                        .is_some()
                    {
                        answered.push(version);
                    }
                }
                Call::Actions(file) => {
                    let uri = format!("file:///p/{file}").parse().unwrap();
                    let document = Document {
                        language: "x".into(),
                        version,
                        rope: Rope::new(),
                    };
                    let ask = Ask::CodeActions {
                        range: 0..0,
                        problems: Box::default(),
                    };
                    asked.push(version);
                    if session.ask(version, &uri, &document, ask, &mut out).is_some() {
                        answered.push(version);
                    }
                }
                Call::Completion(file) => {
                    let uri = format!("file:///p/{file}").parse().unwrap();
                    let document = Document {
                        language: "x".into(),
                        version,
                        rope: Rope::new(),
                    };
                    let ask = Ask::Completion {
                        at: 0,
                        trigger: Trigger::Manual,
                    };
                    asked.push(version);
                    if session.ask(version, &uri, &document, ask, &mut out).is_some() {
                        answered.push(version);
                    }
                }
                Call::ResolveCompletion(file) => {
                    let uri = format!("file:///p/{file}").parse().unwrap();
                    let document = Document {
                        language: "x".into(),
                        version,
                        rope: Rope::new(),
                    };
                    let ask = Ask::ResolveCompletion {
                        raw: r#"{"label":"x"}"#.into(),
                    };
                    asked.push(version);
                    if session.ask(version, &uri, &document, ask, &mut out).is_some() {
                        answered.push(version);
                    }
                }
            }
            answered.extend(held_answers(&mut session));
            for message in out.drain(..) {
                server.take(&message);
            }
            if server.initialized && !session.is_closing() {
                prop_assert_eq!(&server.documents, &model);
            }
        }
        answered.extend(session.abandon("gone").iter().map(id_of));
        answered.extend(held_answers(&mut session));
        answered.sort_unstable();
        prop_assert_eq!(answered, asked, "every request is answered once, or given up on");
    }
}

/// The ids of the requests that were held while the session started and are answered now.
fn held_answers(session: &mut Session) -> Vec<u64> {
    session.take_answers().iter().map(id_of).collect()
}

/// The id of the request an answer is to.
fn id_of(input: &Input) -> u64 {
    match input {
        Input::Hover { id, .. }
        | Input::CodeActions { id, .. }
        | Input::Completion { id, .. }
        | Input::CompletionResolved { id, .. } => *id,
        other => panic!("only answers to requests are held: {other:?}"),
    }
}
