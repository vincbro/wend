//! What is said to one server and what it says, with no process attached.

use std::{
    collections::{BTreeMap, BTreeSet},
    mem,
    ops::Range,
    process,
};

use anyhow::{Result, bail};
use az::SaturatingAs;
use lsp_types::{
    ClientCapabilities, ClientInfo, CodeActionClientCapabilities, CodeActionKind,
    CodeActionKindLiteralSupport, CodeActionLiteralSupport, CompletionClientCapabilities,
    CompletionItemCapability, CompletionItemCapabilityResolveSupport, ConfigurationParams,
    DiagnosticSeverity, DidChangeConfigurationParams, DidChangeTextDocumentParams,
    DidCloseTextDocumentParams, DidOpenTextDocumentParams, DidSaveTextDocumentParams,
    GeneralClientCapabilities, HoverClientCapabilities, HoverParams, InitializeParams,
    InitializedParams, MarkupKind, NumberOrString, PositionEncodingKind, ProgressParams,
    ProgressParamsValue, PublishDiagnosticsClientCapabilities, PublishDiagnosticsParams,
    TextDocumentClientCapabilities, TextDocumentContentChangeEvent, TextDocumentIdentifier,
    TextDocumentItem, TextDocumentPositionParams, TextDocumentSyncClientCapabilities, Uri,
    VersionedTextDocumentIdentifier, WindowClientCapabilities, WorkDoneProgress,
    WorkDoneProgressParams, WorkspaceClientCapabilities, WorkspaceFolder,
    notification::{
        DidChangeConfiguration, DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument,
        DidSaveTextDocument, Exit, Initialized, LogMessage, Notification, Progress,
        PublishDiagnostics,
    },
    request::{
        CodeActionRequest, Completion, HoverRequest, Initialize, RegisterCapability, Request,
        ResolveCompletionItem, Shutdown, UnregisterCapability, WorkDoneProgressCreate,
        WorkspaceConfiguration, WorkspaceFoldersRequest,
    },
};
use serde::Serialize;
use serde_json::{Value, json};
use wend_core::{
    FilePath, Rope,
    actions::{ActionsAnswer, Problem},
    completion::{CompletionAnswer, Trigger},
    diagnostics::{Diagnostic, Position, Severity, Unit},
    input::{HoverAnswer, Input},
    server::ServerState,
};

use crate::lsp::location;

mod code_actions;
mod completion;
mod hover;
mod position;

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

/// What the editor asks a server about a place in a document.
#[derive(Debug, Clone)]
pub(super) enum Ask {
    /// What it says of the text at byte `at`.
    Hover { at: usize },
    /// What it offers to complete at byte `at`.
    Completion { at: usize, trigger: Trigger },
    /// What it leaves out of the completion item `raw`, which it gave.
    ResolveCompletion { raw: Box<str> },
    /// What it can do about the bytes of `range`, with what is wrong there.
    CodeActions {
        range: Range<usize>,
        problems: Box<[Problem]>,
    },
}

impl Ask {
    /// The answer to the request `id` of this kind that says it couldn't be asked, and why.
    pub(super) fn unavailable(&self, id: u64, why: &str) -> Input {
        match self {
            Self::Hover { .. } => Input::Hover {
                id,
                answer: HoverAnswer::Unavailable(why.into()),
            },
            Self::Completion { .. } => Input::Completion {
                id,
                answer: CompletionAnswer::Unavailable(why.into()),
            },
            Self::ResolveCompletion { .. } => Input::CompletionResolved { id, resolved: None },
            Self::CodeActions { .. } => Input::CodeActions {
                id,
                answer: ActionsAnswer::Unavailable(why.into()),
            },
        }
    }

    /// The answer that there is nothing to say, for a place that isn't in the document.
    pub(super) fn nothing(&self, id: u64) -> Input {
        match self {
            Self::Hover { .. } => Input::Hover {
                id,
                answer: HoverAnswer::Nothing,
            },
            Self::Completion { .. } => Input::Completion {
                id,
                answer: CompletionAnswer::Nothing,
            },
            Self::ResolveCompletion { .. } => Input::CompletionResolved { id, resolved: None },
            Self::CodeActions { .. } => Input::CodeActions {
                id,
                answer: ActionsAnswer::Nothing,
            },
        }
    }
}

/// A request sent to the server and not yet answered, with what it takes to read the answer.
#[derive(Debug)]
struct Asked {
    /// The id the editor knows it by.
    id: u64,
    kind: AskedKind,
}

#[derive(Debug)]
enum AskedKind {
    Hover,
    /// What the answer's places are of: the document as it was asked about, and the byte it was
    /// asked at.
    Completion {
        rope: Rope,
        at: usize,
        /// Whether the items can be asked to say more.
        can_resolve: bool,
    },
    ResolveCompletion {
        rope: Rope,
    },
    CodeActions {
        uri: Uri,
        rope: Rope,
    },
}

/// What a server said it can do.
#[derive(Debug, Clone, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag for each thing a server may or may not do, and none is a state of another"
)]
struct Capabilities {
    hover: bool,
    completion: bool,
    /// Whether a completion item can be asked to fill in what it left out.
    resolves_completion: bool,
    /// The characters that start a completion, as a text of them.
    triggers: Box<str>,
    code_actions: bool,
}

/// A request asked while the server starts, which is sent once it has.
#[derive(Debug)]
struct Deferred {
    id: u64,
    uri: Uri,
    document: Document,
    ask: Ask,
}

/// The most requests kept while a server starts. The editor only wants the newest, so more than
/// this is a user pressing a key again and again.
const MAX_DEFERRED: usize = 8;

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
/// After every public call: a server that is starting was told of no document, each held
/// document is held under its own URI, at most `MAX_DEFERRED` requests wait, and none wait while
/// the server runs.
#[derive(Debug)]
pub(super) struct Session {
    /// The name of the server in the config, which is the section it may ask settings by.
    name: Box<str>,
    folder: WorkspaceFolder,
    settings: Value,
    phase: Phase,
    /// What the server counts columns in, UTF-16 until it answers `initialize` with another.
    unit: Unit,
    /// What the server said it answers.
    can: Capabilities,
    /// The requests sent and not answered, by their id here.
    asked: BTreeMap<u64, Asked>,
    next_id: u64,
    /// The URIs the server was sent `didOpen` for.
    opened: BTreeSet<Box<str>>,
    /// What the server said it is at work on, in the order it began, at most `MAX_TASKS`.
    tasks: Vec<Task>,
    /// The requests that came while it started, in the order they came.
    deferred: Vec<Deferred>,
    /// The answers to deferred requests that are ready, which `take_answers` hands over.
    answers: Vec<Input>,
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
            can: Capabilities::default(),
            asked: BTreeMap::new(),
            next_id: FIRST_ID,
            opened: BTreeSet::new(),
            tasks: Vec::new(),
            deferred: Vec::new(),
            answers: Vec::new(),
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
                return Ok(self.asked.remove(&id).map(|asked| match asked.kind {
                    AskedKind::Hover => Input::Hover {
                        id: asked.id,
                        answer: hover::answer(message),
                    },
                    AskedKind::Completion {
                        rope,
                        at,
                        can_resolve,
                    } => Input::Completion {
                        id: asked.id,
                        answer: completion::answer(message, &rope, self.unit, at, can_resolve),
                    },
                    AskedKind::ResolveCompletion { rope } => Input::CompletionResolved {
                        id: asked.id,
                        resolved: completion::resolved(message, &rope, self.unit),
                    },
                    AskedKind::CodeActions { uri, rope } => Input::CodeActions {
                        id: asked.id,
                        answer: code_actions::answer(message, &uri, &rope, self.unit),
                    },
                }));
            }
            (None, _) => {}
        }
        Ok(None)
    }

    /// Asks the server `ask` about `document`, which is the file at `uri`, for the request the
    /// editor knows as `id`. Gives the answer back when the server can't be asked, and otherwise
    /// it comes from `receive`, or the request is in what `abandon` gives.
    pub(super) fn ask(
        &mut self,
        id: u64,
        uri: &Uri,
        document: &Document,
        ask: Ask,
        out: &mut Vec<Value>,
    ) -> Option<Input> {
        let cannot = |why: &str| Some(ask.unavailable(id, &format!("{} {why}", self.name)));
        match self.phase {
            // It is asked once the server has started, or answered if it never does
            Phase::Starting(_) if self.deferred.len() < MAX_DEFERRED => {
                self.deferred.push(Deferred {
                    id,
                    uri: uri.clone(),
                    document: document.clone(),
                    ask,
                });
                self.check_invariants();
                return None;
            }
            Phase::Starting(_) => return cannot("is still starting, and has too many requests"),
            Phase::Closing => return cannot("is stopping"),
            Phase::Running if !self.can_answer(&ask) => {
                return cannot(match ask {
                    Ask::Hover { .. } => "has no docs to give",
                    Ask::Completion { .. } | Ask::ResolveCompletion { .. } => {
                        "has no completions to give"
                    }
                    Ask::CodeActions { .. } => "has no code actions to give",
                });
            }
            Phase::Running if !self.opened.contains(uri.as_str()) => {
                return cannot("doesn't know this file");
            }
            Phase::Running => {}
        }
        let Some((method, params, kind)) = self.request_of(&ask, uri, document) else {
            return Some(ask.nothing(id));
        };
        out.push(request(self.next_id, method, &params));
        self.asked.insert(self.next_id, Asked { id, kind });
        self.next_id += 1;
        self.check_invariants();
        None
    }

    fn can_answer(&self, ask: &Ask) -> bool {
        match ask {
            Ask::Hover { .. } => self.can.hover,
            Ask::Completion { .. } => self.can.completion,
            Ask::ResolveCompletion { .. } => self.can.resolves_completion,
            Ask::CodeActions { .. } => self.can.code_actions,
        }
    }

    /// The method and params that ask the server `ask`, and what its answer is read with. None
    /// when what is asked about isn't in the document.
    fn request_of(
        &self,
        ask: &Ask,
        uri: &Uri,
        document: &Document,
    ) -> Option<(&'static str, Value, AskedKind)> {
        match ask {
            Ask::Hover { at } => {
                let params = HoverParams {
                    text_document_position_params: TextDocumentPositionParams {
                        text_document: TextDocumentIdentifier { uri: uri.clone() },
                        position: position::position(&document.rope, self.unit, *at)?,
                    },
                    work_done_progress_params: WorkDoneProgressParams::default(),
                };
                Some((HoverRequest::METHOD, to_value(&params), AskedKind::Hover))
            }
            Ask::Completion { at, trigger } => {
                let params = completion::params(
                    uri,
                    &document.rope,
                    self.unit,
                    *at,
                    *trigger,
                    &self.can.triggers,
                )?;
                let kind = AskedKind::Completion {
                    rope: document.rope.clone(),
                    at: *at,
                    can_resolve: self.can.resolves_completion,
                };
                Some((Completion::METHOD, to_value(&params), kind))
            }
            Ask::ResolveCompletion { raw } => {
                let params: Value = serde_json::from_str(raw).ok()?;
                let kind = AskedKind::ResolveCompletion {
                    rope: document.rope.clone(),
                };
                Some((ResolveCompletionItem::METHOD, params, kind))
            }
            Ask::CodeActions { range, problems } => {
                let params = code_actions::params(uri, &document.rope, self.unit, range, problems)?;
                let kind = AskedKind::CodeActions {
                    uri: uri.clone(),
                    rope: document.rope.clone(),
                };
                Some((CodeActionRequest::METHOD, to_value(&params), kind))
            }
        }
    }

    /// The requests that will get no answer, answered with `why`, for when the server is given
    /// up on. They are no longer waited for.
    pub(super) fn abandon(&mut self, why: &str) -> Vec<Input> {
        let waiting = mem::take(&mut self.deferred)
            .into_iter()
            .map(|deferred| deferred.ask.unavailable(deferred.id, why));
        let asked = mem::take(&mut self.asked)
            .into_values()
            .map(|asked| match asked.kind {
                AskedKind::Hover => Ask::Hover { at: 0 }.unavailable(asked.id, why),
                AskedKind::Completion { .. } => Ask::Completion {
                    at: 0,
                    trigger: Trigger::Manual,
                }
                .unavailable(asked.id, why),
                AskedKind::ResolveCompletion { .. } => {
                    Ask::ResolveCompletion { raw: "".into() }.unavailable(asked.id, why)
                }
                AskedKind::CodeActions { .. } => Ask::CodeActions {
                    range: 0..0,
                    problems: Box::default(),
                }
                .unavailable(asked.id, why),
            });
        let abandoned = asked.chain(waiting).collect();
        self.check_invariants();
        abandoned
    }

    /// The answers that are ready for requests that were held while the server started, which are
    /// the ones that couldn't be sent to it.
    pub(super) fn take_answers(&mut self) -> Vec<Input> {
        mem::take(&mut self.answers)
    }

    fn initialized(&mut self, message: &Value, out: &mut Vec<Value>) -> Result<()> {
        match accepted(message) {
            Ok((unit, can)) => {
                self.unit = unit;
                self.can = can;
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
        // Now that it knows the files, what was asked while it started is asked of it
        for Deferred {
            id,
            uri,
            document,
            ask,
        } in mem::take(&mut self.deferred)
        {
            if let Some(answer) = self.ask(id, &uri, &document, ask, out) {
                self.answers.push(answer);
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
            self.deferred.len() <= MAX_DEFERRED,
            "no more requests are held than the most"
        );
        assert!(
            self.deferred.is_empty() || !matches!(self.phase, Phase::Running),
            "a request held while the server started is asked of it as it is running"
        );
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
fn accepted(message: &Value) -> Result<(Unit, Capabilities)> {
    if let Some(error) = message.get("error").filter(|error| !error.is_null()) {
        let said = error["message"].as_str().unwrap_or("no reason given");
        bail!("it refused to start: {said}");
    }
    let capabilities = &message["result"]["capabilities"];
    let offers = |provider: &str| {
        let provider = &capabilities[provider];
        provider.is_object() || provider.as_bool() == Some(true)
    };
    let can = Capabilities {
        hover: offers("hoverProvider"),
        completion: capabilities["completionProvider"].is_object(),
        resolves_completion: capabilities["completionProvider"]["resolveProvider"].as_bool()
            == Some(true),
        triggers: capabilities["completionProvider"]["triggerCharacters"]
            .as_array()
            .map(|list| list.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default(),
        code_actions: offers("codeActionProvider"),
    };
    match capabilities["positionEncoding"].as_str() {
        None | Some("utf-16") => Ok((Unit::Utf16, can)),
        Some("utf-8") => Ok((Unit::Utf8, can)),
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
                code_action: Some(CodeActionClientCapabilities {
                    code_action_literal_support: Some(CodeActionLiteralSupport {
                        code_action_kind: CodeActionKindLiteralSupport {
                            value_set: [
                                CodeActionKind::QUICKFIX,
                                CodeActionKind::REFACTOR,
                                CodeActionKind::REFACTOR_EXTRACT,
                                CodeActionKind::REFACTOR_INLINE,
                                CodeActionKind::REFACTOR_REWRITE,
                                CodeActionKind::SOURCE,
                                CodeActionKind::SOURCE_ORGANIZE_IMPORTS,
                            ]
                            .map(|kind| kind.as_str().to_owned())
                            .to_vec(),
                        },
                    }),
                    is_preferred_support: Some(true),
                    disabled_support: Some(true),
                    ..CodeActionClientCapabilities::default()
                }),
                completion: Some(CompletionClientCapabilities {
                    completion_item: Some(CompletionItemCapability {
                        // Servers that import by themselves only do it for a client that asks
                        // for the edits when an item is picked. `detail` is not asked to be
                        // resolved: a server then leaves it out of the list, and a row would
                        // show it only after it was picked
                        resolve_support: Some(CompletionItemCapabilityResolveSupport {
                            properties: vec!["additionalTextEdits".to_owned()],
                        }),
                        ..CompletionItemCapability::default()
                    }),
                    ..CompletionClientCapabilities::default()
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

fn to_value(params: &impl Serialize) -> Value {
    serde_json::to_value(params).expect("the parameters of a request are plain data")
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
