//! What is said to one server and what it says, with no process attached.

use std::{
    collections::{BTreeMap, BTreeSet},
    mem, process,
};

use anyhow::{Result, bail};
use az::SaturatingAs;
use lsp_types::{
    ClientCapabilities, ClientInfo, ConfigurationParams, DiagnosticSeverity,
    DidChangeConfigurationParams, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DidSaveTextDocumentParams, GeneralClientCapabilities,
    HoverClientCapabilities, HoverParams, InitializeParams, InitializedParams, MarkupKind,
    NumberOrString, PositionEncodingKind, ProgressParams, ProgressParamsValue,
    PublishDiagnosticsClientCapabilities, PublishDiagnosticsParams, TextDocumentClientCapabilities,
    TextDocumentContentChangeEvent, TextDocumentIdentifier, TextDocumentItem,
    TextDocumentPositionParams, TextDocumentSyncClientCapabilities, Uri,
    VersionedTextDocumentIdentifier, WindowClientCapabilities, WorkDoneProgress,
    WorkDoneProgressParams, WorkspaceClientCapabilities, WorkspaceFolder,
    notification::{
        DidChangeConfiguration, DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument,
        DidSaveTextDocument, Exit, Initialized, LogMessage, Notification, Progress,
        PublishDiagnostics,
    },
    request::{
        HoverRequest, Initialize, RegisterCapability, Request, Shutdown, UnregisterCapability,
        WorkDoneProgressCreate, WorkspaceConfiguration, WorkspaceFoldersRequest,
    },
};
use serde::Serialize;
use serde_json::{Value, json};
use wend_core::{
    FilePath, Rope,
    diagnostics::{Diagnostic, Position, Severity, Unit},
    input::{HoverAnswer, Input},
    server::ServerState,
};

use crate::lsp::location;

mod hover;

#[cfg(test)]
mod fuzz;

const INITIALIZE_ID: u64 = 1;
const SHUTDOWN_ID: u64 = 2;
/// The id of the first request after those two. They count up from it.
const FIRST_ID: u64 = 3;

/// The JSON-RPC code for a request whose method the receiver doesn't have.
const METHOD_NOT_FOUND: i32 = -32601;

/// The text of a document as the server should have it.
#[derive(Debug, Clone)]
pub(crate) struct Document {
    pub(crate) language: Box<str>,
    pub(crate) version: u64,
    pub(crate) rope: Rope,
}

#[derive(Debug)]
struct Held {
    uri: Uri,
    document: Document,
    is_saved: bool,
}

#[derive(Debug)]
enum Phase {
    /// `initialize` is sent and not answered. The newest of each document waits.
    Starting(BTreeMap<Box<str>, Held>),
    Running,
    /// `shutdown` is sent, or the server never started. Nothing more is told to it.
    Closing,
}

/// The conversation with one server. Each call adds the messages to send to `out`.
///
/// After every public call: a server that is starting was told of no document, and each held
/// document is held under its own URI.
#[derive(Debug)]
pub(super) struct Session {
    /// The name of the server in the config, which is the section it may ask settings by.
    name: Box<str>,
    folder: WorkspaceFolder,
    settings: Value,
    phase: Phase,
    /// What the server counts columns in, UTF-16 until it answers `initialize` with another.
    unit: Unit,
    /// Whether the server said it answers hover requests.
    can_hover: bool,
    /// The requests sent and not answered, by their id here, each with the id the editor knows
    /// it by.
    asked: BTreeMap<u64, u64>,
    next_id: u64,
    /// The URIs the server was sent `didOpen` for.
    opened: BTreeSet<Box<str>>,
    /// What the server said it is at work on, in the order it began, at most `MAX_TASKS`.
    tasks: Vec<Task>,
}

/// Something a server tells of its progress with.
#[derive(Debug)]
struct Task {
    token: NumberOrString,
    title: Box<str>,
    percent: Option<u8>,
}

/// The most tasks kept, so a server that never ends one doesn't fill the memory.
const MAX_TASKS: usize = 64;

impl Session {
    /// Starts the conversation, adding `initialize` to `out`.
    pub(super) fn new(
        name: &str,
        root: Uri,
        options: Option<Value>,
        settings: Value,
        out: &mut Vec<Value>,
    ) -> Self {
        let folder = WorkspaceFolder {
            name: folder_name(root.as_str()).into(),
            uri: root,
        };
        out.push(request(
            INITIALIZE_ID,
            Initialize::METHOD,
            &initialize_params(&folder, options),
        ));
        let session = Self {
            name: name.into(),
            folder,
            settings,
            phase: Phase::Starting(BTreeMap::new()),
            unit: Unit::Utf16,
            can_hover: false,
            asked: BTreeMap::new(),
            next_id: FIRST_ID,
            opened: BTreeSet::new(),
            tasks: Vec::new(),
        };
        session.check_invariants();
        session
    }

    pub(super) fn is_closing(&self) -> bool {
        matches!(self.phase, Phase::Closing)
    }

    /// What the server is doing, the task it began first when it is at work on several.
    pub(super) fn state(&self) -> ServerState {
        if matches!(self.phase, Phase::Starting(_)) {
            return ServerState::Starting;
        }
        self.tasks
            .first()
            .map_or(ServerState::Ready, |task| ServerState::Busy {
                task: task.title.clone(),
                percent: task.percent,
            })
    }

    /// Takes in what a server says of a task it is at work on.
    fn progress(&mut self, params: &Value) {
        let Ok(params) = serde_json::from_value::<ProgressParams>(params.clone()) else {
            return;
        };
        let ProgressParamsValue::WorkDone(progress) = params.value;
        let known = self
            .tasks
            .iter()
            .position(|task| task.token == params.token);
        let capped = |percent: u32| percent.min(100).saturating_as::<u8>();
        match (progress, known) {
            (WorkDoneProgress::Begin(begin), None) if self.tasks.len() < MAX_TASKS => {
                self.tasks.push(Task {
                    token: params.token,
                    title: begin.title.into(),
                    percent: begin.percentage.map(capped),
                });
            }
            // A report that doesn't say how far leaves what was said before
            (WorkDoneProgress::Report(report), Some(index)) => {
                if let Some(percent) = report.percentage {
                    self.tasks[index].percent = Some(capped(percent));
                }
            }
            (WorkDoneProgress::End(_), Some(index)) => {
                self.tasks.remove(index);
            }
            _ => {}
        }
    }

    /// Tells the server what the document at `uri` holds now.
    pub(super) fn sync(&mut self, uri: Uri, document: Document, out: &mut Vec<Value>) {
        match &mut self.phase {
            Phase::Starting(held) => {
                let is_saved = held.get(uri.as_str()).is_some_and(|entry| entry.is_saved);
                held.insert(
                    uri.as_str().into(),
                    Held {
                        uri,
                        document,
                        is_saved,
                    },
                );
            }
            Phase::Running => self.tell(uri, &document, out),
            Phase::Closing => {}
        }
        self.check_invariants();
    }

    /// Tells the server the file at `uri` was written, if it has it open or queued while starting.
    /// Returns whether the save was accepted.
    pub(super) fn saved(&mut self, uri: &Uri, out: &mut Vec<Value>) -> bool {
        let is_handled = match &mut self.phase {
            Phase::Starting(held) => {
                if let Some(entry) = held.get_mut(uri.as_str()) {
                    entry.is_saved = true;
                    true
                } else {
                    false
                }
            }
            Phase::Running if self.opened.contains(uri.as_str()) => {
                out.push(did_save(uri));
                true
            }
            Phase::Running | Phase::Closing => false,
        };
        self.check_invariants();
        is_handled
    }

    /// Forgets the document at `uri`, and tells the server if it was told of it.
    pub(super) fn close(&mut self, uri: &Uri, out: &mut Vec<Value>) {
        if let Phase::Starting(held) = &mut self.phase {
            held.remove(uri.as_str());
        } else if self.opened.remove(uri.as_str()) && matches!(self.phase, Phase::Running) {
            let params = DidCloseTextDocumentParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
            };
            out.push(notification(DidCloseTextDocument::METHOD, &params));
        }
        self.check_invariants();
    }

    /// Takes a message from the server, and returns what it says for the editor. An error is why
    /// the server can't be used, after which the session is closing.
    pub(super) fn receive(
        &mut self,
        message: &Value,
        out: &mut Vec<Value>,
    ) -> Result<Option<Input>> {
        let result = match (
            message.get("method").and_then(Value::as_str),
            message.get("id"),
        ) {
            (Some(method), Some(id)) => {
                out.push(self.answer(id, method, &message["params"]));
                Ok(None)
            }
            (None, Some(id)) => self.response(id, message, out),
            (Some(PublishDiagnostics::METHOD), None) => Ok(self.diagnostics(&message["params"])),
            (Some(Progress::METHOD), None) => {
                self.progress(&message["params"]);
                Ok(None)
            }
            // Nothing else the server says unasked is used yet
            (_, None) => Ok(None),
        };
        self.check_invariants();
        result
    }

    /// Asks the server to end. A server that is still starting is only told to exit.
    pub(super) fn shutdown(&mut self, out: &mut Vec<Value>) {
        match mem::replace(&mut self.phase, Phase::Closing) {
            Phase::Starting(_) => out.push(notification(Exit::METHOD, &Value::Null)),
            Phase::Running => out.push(request(SHUTDOWN_ID, Shutdown::METHOD, &Value::Null)),
            Phase::Closing => {}
        }
        self.check_invariants();
    }

    fn response(
        &mut self,
        id: &Value,
        message: &Value,
        out: &mut Vec<Value>,
    ) -> Result<Option<Input>> {
        match (id.as_u64(), &self.phase) {
            (Some(INITIALIZE_ID), Phase::Starting(_)) => self.initialized(message, out)?,
            (Some(SHUTDOWN_ID), Phase::Closing) => {
                out.push(notification(Exit::METHOD, &Value::Null));
            }
            (Some(id), _) => {
                return Ok(self.asked.remove(&id).map(|id| Input::Hover {
                    id,
                    answer: hover::answer(message),
                }));
            }
            (None, _) => {}
        }
        Ok(None)
    }

    /// Asks the server what it says of byte `at` of `document`, which is the file at `uri`, for
    /// the request the editor knows as `id`. Gives the answer back when the server can't be
    /// asked, and otherwise it comes from `receive`, or the request is in what `abandon` gives.
    pub(super) fn hover(
        &mut self,
        id: u64,
        uri: &Uri,
        document: &Document,
        at: usize,
        out: &mut Vec<Value>,
    ) -> Option<HoverAnswer> {
        let cannot = |why: &str| {
            Some(HoverAnswer::Unavailable(
                format!("{} {why}", self.name).into(),
            ))
        };
        match self.phase {
            Phase::Starting(_) => return cannot("is still starting"),
            Phase::Closing => return cannot("is stopping"),
            Phase::Running if !self.can_hover => return cannot("has no docs to give"),
            Phase::Running if !self.opened.contains(uri.as_str()) => {
                return cannot("doesn't know this file");
            }
            Phase::Running => {}
        }
        let Some(position) = hover::position(&document.rope, self.unit, at) else {
            return Some(HoverAnswer::Nothing);
        };
        let params = HoverParams {
            text_document_position_params: TextDocumentPositionParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                position,
            },
            work_done_progress_params: WorkDoneProgressParams::default(),
        };
        out.push(request(self.next_id, HoverRequest::METHOD, &params));
        self.asked.insert(self.next_id, id);
        self.next_id += 1;
        self.check_invariants();
        None
    }

    /// The requests that will get no answer, by the ids the editor knows them by, for when the
    /// server is given up on. They are no longer waited for.
    pub(super) fn abandon(&mut self) -> Vec<u64> {
        mem::take(&mut self.asked).into_values().collect()
    }

    fn initialized(&mut self, message: &Value, out: &mut Vec<Value>) -> Result<()> {
        match accepted(message) {
            Ok((unit, can_hover)) => {
                self.unit = unit;
                self.can_hover = can_hover;
            }
            Err(err) => {
                self.phase = Phase::Closing;
                return Err(err);
            }
        }
        out.push(notification(Initialized::METHOD, &InitializedParams {}));
        if !self.settings.is_null() {
            let params = DidChangeConfigurationParams {
                settings: self.settings.clone(),
            };
            out.push(notification(DidChangeConfiguration::METHOD, &params));
        }
        let Phase::Starting(held) = mem::replace(&mut self.phase, Phase::Running) else {
            return Ok(());
        };
        for entry in held.into_values() {
            self.tell(entry.uri.clone(), &entry.document, out);
            if entry.is_saved {
                out.push(did_save(&entry.uri));
            }
        }
        Ok(())
    }

    fn tell(&mut self, uri: Uri, document: &Document, out: &mut Vec<Value>) {
        let version = document.version.saturating_as::<i32>();
        let text = document.rope.to_string();
        if self.opened.insert(uri.as_str().into()) {
            let params = DidOpenTextDocumentParams {
                text_document: TextDocumentItem {
                    uri,
                    language_id: document.language.to_string(),
                    version,
                    text,
                },
            };
            out.push(notification(DidOpenTextDocument::METHOD, &params));
            return;
        }
        let params = DidChangeTextDocumentParams {
            text_document: VersionedTextDocumentIdentifier { uri, version },
            // A change with no range is the whole text
            content_changes: vec![TextDocumentContentChangeEvent {
                range: None,
                range_length: None,
                text,
            }],
        };
        out.push(notification(DidChangeTextDocument::METHOD, &params));
    }

    /// What a running server published, none when it can't be read or isn't of a file here.
    fn diagnostics(&self, params: &Value) -> Option<Input> {
        if !matches!(self.phase, Phase::Running) {
            return None;
        }
        let params = serde_json::from_value::<PublishDiagnosticsParams>(params.clone()).ok()?;
        Some(Input::Diagnostics {
            path: FilePath::new(&location::path(params.uri.as_str())?)?,
            server: self.name.clone(),
            version: params
                .version
                .and_then(|version| u64::try_from(version).ok()),
            unit: self.unit,
            items: params.diagnostics.into_iter().map(diagnostic).collect(),
        })
    }

    /// The answer to what the server asks. A request is never left unanswered, since a server
    /// may wait for it, and what it only registers is accepted, since an error stops some.
    fn answer(&self, id: &Value, method: &str, params: &Value) -> Value {
        let result = match method {
            RegisterCapability::METHOD
            | UnregisterCapability::METHOD
            | WorkDoneProgressCreate::METHOD => Value::Null,
            WorkspaceFoldersRequest::METHOD => json!([self.folder]),
            WorkspaceConfiguration::METHOD => self.configuration(params),
            _ => {
                let error = json!({"code": METHOD_NOT_FOUND, "message": "method not found"});
                return json!({"jsonrpc": "2.0", "id": id, "error": error});
            }
        };
        json!({"jsonrpc": "2.0", "id": id, "result": result})
    }

    /// One value for each item asked for, in order.
    fn configuration(&self, params: &Value) -> Value {
        let Ok(params) = serde_json::from_value::<ConfigurationParams>(params.clone()) else {
            return json!([]);
        };
        params
            .items
            .iter()
            .map(|item| self.section(item.section.as_deref()))
            .collect()
    }

    /// The settings under the dotted path `section`. The server's own name is all of them, when
    /// they have no table of that name.
    fn section(&self, section: Option<&str>) -> Value {
        let Some(section) = section.filter(|section| !section.is_empty()) else {
            return self.settings.clone();
        };
        let found = section
            .split('.')
            .try_fold(&self.settings, |value, key| value.get(key));
        match found {
            Some(value) => value.clone(),
            None if section == &*self.name => self.settings.clone(),
            None => Value::Null,
        }
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(self.tasks.len() <= MAX_TASKS, "progress keeps no more");
        assert!(
            self.asked
                .keys()
                .all(|id| (FIRST_ID..self.next_id).contains(id)),
            "a request has an id that was given out"
        );
        let Phase::Starting(held) = &self.phase else {
            return;
        };
        assert!(
            self.opened.is_empty(),
            "a server that hasn't started was told of no document"
        );
        assert!(
            held.iter().all(|(key, entry)| &**key == entry.uri.as_str()),
            "a document is held under its own URI"
        );
    }
}

/// The text of `message` when it is one the server asks to have logged.
pub(super) fn logged(message: &Value) -> Option<Box<str>> {
    if message.get("method").and_then(Value::as_str) != Some(LogMessage::METHOD)
        || message.get("id").is_some()
    {
        return None;
    }
    message["params"]["message"].as_str().map(Into::into)
}

/// What the server counts columns in, when its answer to `initialize` is one to go on with.
fn accepted(message: &Value) -> Result<(Unit, bool)> {
    if let Some(error) = message.get("error").filter(|error| !error.is_null()) {
        let said = error["message"].as_str().unwrap_or("no reason given");
        bail!("it refused to start: {said}");
    }
    let capabilities = &message["result"]["capabilities"];
    let hover = &capabilities["hoverProvider"];
    let can_hover = hover.is_object() || hover.as_bool() == Some(true);
    match capabilities["positionEncoding"].as_str() {
        None | Some("utf-16") => Ok((Unit::Utf16, can_hover)),
        Some("utf-8") => Ok((Unit::Utf8, can_hover)),
        Some(other) => bail!("it picked the position encoding {other}"),
    }
}

fn initialize_params(folder: &WorkspaceFolder, options: Option<Value>) -> InitializeParams {
    #[allow(deprecated, reason = "older servers only read `root_uri`")]
    InitializeParams {
        process_id: Some(process::id()),
        root_uri: Some(folder.uri.clone()),
        workspace_folders: Some(vec![folder.clone()]),
        initialization_options: options,
        client_info: Some(ClientInfo {
            name: "wend".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
        }),
        capabilities: ClientCapabilities {
            general: Some(GeneralClientCapabilities {
                position_encodings: Some(vec![
                    PositionEncodingKind::UTF8,
                    PositionEncodingKind::UTF16,
                ]),
                ..GeneralClientCapabilities::default()
            }),
            text_document: Some(TextDocumentClientCapabilities {
                synchronization: Some(TextDocumentSyncClientCapabilities {
                    did_save: Some(true),
                    ..TextDocumentSyncClientCapabilities::default()
                }),
                publish_diagnostics: Some(PublishDiagnosticsClientCapabilities {
                    version_support: Some(true),
                    ..PublishDiagnosticsClientCapabilities::default()
                }),
                hover: Some(HoverClientCapabilities {
                    content_format: Some(vec![MarkupKind::Markdown, MarkupKind::PlainText]),
                    ..HoverClientCapabilities::default()
                }),
                ..TextDocumentClientCapabilities::default()
            }),
            window: Some(WindowClientCapabilities {
                work_done_progress: Some(true),
                ..WindowClientCapabilities::default()
            }),
            workspace: Some(WorkspaceClientCapabilities {
                configuration: Some(true),
                workspace_folders: Some(true),
                ..WorkspaceClientCapabilities::default()
            }),
            ..ClientCapabilities::default()
        },
        ..InitializeParams::default()
    }
}

fn diagnostic(said: lsp_types::Diagnostic) -> Diagnostic {
    let position = |at: lsp_types::Position| Position {
        line: at.line,
        column: at.character,
    };
    Diagnostic {
        start: position(said.range.start),
        end: position(said.range.end),
        // A server may leave it to the client, and one it says nothing of is not to be missed
        severity: match said.severity {
            Some(DiagnosticSeverity::WARNING) => Severity::Warning,
            Some(DiagnosticSeverity::INFORMATION) => Severity::Information,
            Some(DiagnosticSeverity::HINT) => Severity::Hint,
            _ => Severity::Error,
        },
        message: said.message.into(),
        source: said.source.map(Into::into),
        code: said.code.map(|code| match code {
            NumberOrString::Number(number) => number.to_string().into(),
            NumberOrString::String(text) => text.into(),
        }),
    }
}

/// The last part of a URI, which names its folder.
fn folder_name(uri: &str) -> &str {
    let path = uri.strip_prefix("file://").unwrap_or(uri);
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() && path.starts_with('/') {
        return "/";
    }
    trimmed.rsplit('/').next().unwrap_or_default()
}

fn did_save(uri: &Uri) -> Value {
    let params = DidSaveTextDocumentParams {
        text_document: TextDocumentIdentifier { uri: uri.clone() },
        text: None,
    };
    notification(DidSaveTextDocument::METHOD, &params)
}

fn request(id: u64, method: &str, params: &impl Serialize) -> Value {
    let mut message = notification(method, params);
    message["id"] = id.into();
    message
}

fn notification(method: &str, params: &impl Serialize) -> Value {
    let params = serde_json::to_value(params).expect("the protocol's types are plain data");
    if params.is_null() {
        return json!({"jsonrpc": "2.0", "method": method});
    }
    json!({"jsonrpc": "2.0", "method": method, "params": params})
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn uri(text: &str) -> Uri {
        text.parse().unwrap()
    }

    fn document(version: u64, text: &str) -> Document {
        Document {
            language: "rust".into(),
            version,
            rope: Rope::from(text),
        }
    }

    fn started(settings: Value) -> (Session, Vec<Value>) {
        let mut out = vec![];
        let session = Session::new("ra", uri("file:///p"), None, settings, &mut out);
        (session, out)
    }

    fn methods(out: &[Value]) -> Vec<&str> {
        out.iter()
            .map(|message| message["method"].as_str().unwrap_or("(answer)"))
            .collect()
    }

    fn ready(session: &mut Session, out: &mut Vec<Value>) {
        let answer = json!({"id": INITIALIZE_ID, "result": {"capabilities": {}}});
        session.receive(&answer, out).unwrap();
    }

    #[test]
    fn documents_wait_for_the_server_and_only_the_newest_of_each_is_sent() {
        let (mut session, mut out) = started(Value::Null);
        session.sync(uri("file:///p/a"), document(1, "a"), &mut out);
        session.sync(uri("file:///p/a"), document(2, "ab"), &mut out);
        assert_eq!(methods(&out), ["initialize"], "nothing before it answers");

        out.clear();
        ready(&mut session, &mut out);

        assert_eq!(methods(&out), ["initialized", "textDocument/didOpen"]);
        assert_eq!(out[1]["params"]["textDocument"]["text"], "ab");
        assert_eq!(out[1]["params"]["textDocument"]["version"], 2);
    }

    #[test]
    fn a_document_is_opened_once_and_then_changed_whole() {
        let (mut session, mut out) = started(Value::Null);
        ready(&mut session, &mut out);
        out.clear();

        session.sync(uri("file:///p/a"), document(1, "a"), &mut out);
        session.sync(uri("file:///p/a"), document(2, "b"), &mut out);

        assert_eq!(
            methods(&out),
            ["textDocument/didOpen", "textDocument/didChange"]
        );
        assert_eq!(out[1]["params"]["contentChanges"], json!([{"text": "b"}]));
    }

    #[test]
    fn a_closed_document_is_opened_again_as_a_new_one() {
        let (mut session, mut out) = started(Value::Null);
        ready(&mut session, &mut out);
        out.clear();

        session.sync(uri("file:///p/a"), document(5, "a"), &mut out);
        session.close(&uri("file:///p/a"), &mut out);
        session.close(&uri("file:///p/a"), &mut out);
        session.sync(uri("file:///p/a"), document(0, "b"), &mut out);

        assert_eq!(
            methods(&out),
            [
                "textDocument/didOpen",
                "textDocument/didClose",
                "textDocument/didOpen"
            ]
        );
    }

    #[test]
    fn a_server_that_refuses_or_picks_another_encoding_is_not_used() {
        for answer in [
            json!({"id": INITIALIZE_ID, "error": {"code": 1, "message": "no"}}),
            json!({"id": INITIALIZE_ID, "result": {"capabilities": {"positionEncoding": "utf-32"}}}),
        ] {
            let (mut session, mut out) = started(Value::Null);

            assert!(session.receive(&answer, &mut out).is_err());
            assert!(session.is_closing());
        }
    }

    fn published(uri: &str) -> Value {
        let range =
            json!({"start": {"line": 1, "character": 2}, "end": {"line": 3, "character": 4}});
        json!({"method": "textDocument/publishDiagnostics", "params": {
            "uri": uri,
            "version": 7,
            "diagnostics": [
                {"range": range, "severity": 2, "message": "m", "source": "s", "code": 5},
                {"range": range, "message": "n"},
            ],
        }})
    }

    #[test]
    fn published_diagnostics_are_passed_on_as_the_server_counts_them() {
        for (capabilities, expected) in [
            (json!({}), Unit::Utf16),
            (json!({"positionEncoding": "utf-8"}), Unit::Utf8),
        ] {
            let (mut session, mut out) = started(Value::Null);
            let answer = json!({"id": INITIALIZE_ID, "result": {"capabilities": capabilities}});
            session.receive(&answer, &mut out).unwrap();

            let said = session
                .receive(&published("file:///p/a%20b"), &mut out)
                .unwrap();

            let Some(Input::Diagnostics {
                path,
                server,
                version,
                unit,
                items,
            }) = said
            else {
                panic!("no diagnostics: {said:?}");
            };
            assert_eq!(path.as_path(), Path::new("/p/a b"));
            assert_eq!((&*server, version, unit), ("ra", Some(7), expected));
            assert_eq!(
                items[0],
                Diagnostic {
                    start: Position { line: 1, column: 2 },
                    end: Position { line: 3, column: 4 },
                    severity: Severity::Warning,
                    message: "m".into(),
                    source: Some("s".into()),
                    code: Some("5".into()),
                }
            );
            assert_eq!(items[1].severity, Severity::Error, "none given");
        }
    }

    #[test]
    fn diagnostics_that_cannot_be_used_are_left_out() {
        let (mut session, mut out) = started(Value::Null);
        let early = session.receive(&published("file:///p/a"), &mut out);
        assert!(early.unwrap().is_none(), "it hasn't answered");
        ready(&mut session, &mut out);

        for message in [
            published("untitled:a"),
            json!({"method": "textDocument/publishDiagnostics", "params": {"uri": 1}}),
        ] {
            assert!(session.receive(&message, &mut out).unwrap().is_none());
        }
    }

    fn progress(token: &str, value: &Value) -> Value {
        json!({"method": "$/progress", "params": {"token": token, "value": value}})
    }

    #[test]
    fn the_state_follows_the_start_and_the_first_task_that_runs() {
        let (mut session, mut out) = started(Value::Null);
        assert_eq!(session.state(), ServerState::Starting);
        ready(&mut session, &mut out);
        assert_eq!(session.state(), ServerState::Ready);
        let busy = |task: &str, percent| ServerState::Busy {
            task: task.into(),
            percent,
        };
        let mut said = |token, value| {
            session.receive(&progress(token, &value), &mut out).unwrap();
            session.state()
        };

        let begin = json!({"kind": "begin", "title": "indexing"});
        assert_eq!(said("a", begin), busy("indexing", None));
        let second = json!({"kind": "begin", "title": "checking", "percentage": 5});
        assert_eq!(said("b", second), busy("indexing", None), "the first");
        let report = json!({"kind": "report", "percentage": 200});
        assert_eq!(said("a", report), busy("indexing", Some(100)));
        let quiet = json!({"kind": "report"});
        assert_eq!(said("a", quiet), busy("indexing", Some(100)), "kept");
        assert_eq!(said("a", json!({"kind": "end"})), busy("checking", Some(5)));
        assert_eq!(said("b", json!({"kind": "end"})), ServerState::Ready);
        assert_eq!(
            said("c", json!({"kind": "end"})),
            ServerState::Ready,
            "never begun"
        );
    }

    #[test]
    fn the_requests_of_the_server_are_answered() {
        let (mut session, mut out) = started(json!({"check": {"command": "clippy"}}));
        out.clear();
        let ask =
            |method: &str, params: Value| json!({"id": "x", "method": method, "params": params});
        let items = json!({"items": [{"section": "ra"}, {"section": "check.command"}, {"section": "other"}]});

        for (method, params) in [
            ("client/registerCapability", json!({"registrations": []})),
            ("workspace/configuration", items),
            ("workspace/applyEdit", json!({})),
        ] {
            session.receive(&ask(method, params), &mut out).unwrap();
        }

        assert_eq!(out[0], json!({"jsonrpc": "2.0", "id": "x", "result": null}));
        assert_eq!(
            out[1]["result"],
            json!([{"check": {"command": "clippy"}}, "clippy", null])
        );
        assert_eq!(out[2]["error"]["code"], METHOD_NOT_FOUND);
    }

    #[test]
    fn only_a_message_to_log_is_logged() {
        let said = json!({"method": "window/logMessage", "params": {"type": 3, "message": "hi"}});

        assert_eq!(logged(&said).as_deref(), Some("hi"));
        assert_eq!(logged(&published("file:///a")), None);
    }

    #[test]
    fn shutting_down_asks_first_and_then_says_exit() {
        let (mut session, mut out) = started(Value::Null);
        ready(&mut session, &mut out);
        out.clear();

        session.shutdown(&mut out);
        session.sync(uri("file:///p/a"), document(1, "a"), &mut out);
        session
            .receive(
                &json!({"id": 7, "method": "client/registerCapability"}),
                &mut out,
            )
            .unwrap();
        session
            .receive(&json!({"id": SHUTDOWN_ID, "result": null}), &mut out)
            .unwrap();

        assert_eq!(methods(&out), ["shutdown", "(answer)", "exit"]);
    }

    #[test]
    fn saved_while_starting_sends_did_save_after_initialize() {
        let (mut session, mut out) = started(Value::Null);
        out.clear();

        let file = uri("file:///p/a.rs");
        session.sync(file.clone(), document(1, "a"), &mut out);
        assert!(
            session.saved(&file, &mut out),
            "saving a held document while starting is recorded"
        );
        assert!(out.is_empty(), "nothing is sent before initialize returns");

        ready(&mut session, &mut out);
        assert!(
            methods(&out).contains(&DidSaveTextDocument::METHOD),
            "didSave is sent once initialize completes: {:?}",
            methods(&out)
        );
    }

    #[test]
    fn initialize_with_null_error_is_accepted() {
        let answer = json!({"id": INITIALIZE_ID, "result": {}, "error": null});
        assert_eq!(accepted(&answer).unwrap().0, Unit::Utf16);
    }

    #[test]
    fn folder_name_of_filesystem_root_is_slash() {
        assert_eq!(folder_name("file:///"), "/");
    }
}
