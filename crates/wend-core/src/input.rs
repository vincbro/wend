use std::{path::Path, time::Duration};

use crop::Rope;
use wend_harness::{
    Event as HarnessEvent, InboxItem, ModelGroup, ProjectRecord, RunId, TaskRecord,
};

use crate::{
    FilePath,
    actions::ActionsAnswer,
    completion::{CompletionAnswer, Resolved},
    config::{Config, LanguageSettings},
    diagnostics::{Diagnostic, Unit},
    frame::{Area, Frame},
    input::{action::Action, key::Key},
    places::Places,
    server::{ServerKey, ServerState},
    syntax::LanguageTag,
    theme::Theme,
};

pub mod action;
mod error;
pub use error::{Error, Result};
mod failure;
pub use failure::Failure;
mod message;
pub use message::Message;
pub mod key;
mod mode;
pub use mode::Mode;

/// The files of a tree-sitter grammar: the compiled grammar and the source of its highlights
/// query, and of its injections query, which is empty for a grammar with none, and the grammars
/// that overlay it.
#[derive(Debug, Clone)]
pub struct GrammarFiles {
    pub wasm: Box<[u8]>,
    pub highlights: Box<[u8]>,
    pub injections: Box<[u8]>,
    pub overlays: Box<[OverlayFiles]>,
}

/// The files of a grammar that parses parts of the text of the one it overlays, such as
/// `markdown_inline` for the inline parts of Markdown. `on` names the kinds of node of the
/// grammar it overlays that it parses, each without its named children.
#[derive(Debug, Clone)]
pub struct OverlayFiles {
    pub tag: LanguageTag,
    pub wasm: Box<[u8]>,
    pub highlights: Box<[u8]>,
    pub on: Box<[Box<str>]>,
}

/// One entry of a directory returned by the frontend in answer to `Output::ListDir`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: Box<str>,
    pub is_dir: bool,
}

/// What the frontend found when it was asked for a file to preview.
#[derive(Debug, Clone)]
pub enum PreviewFile {
    /// The file at `path` holds `text`, or starts with it for a file too long to preview whole.
    Text { path: FilePath, text: Box<str> },
    /// The file can't be previewed, for `reason`.
    Unavailable { reason: Box<str> },
}

/// What a running command did.
#[derive(Debug, Clone)]
pub enum ShellEvent {
    /// The next text it printed, on its output and its error output together, in the order it
    /// came.
    Output(Box<str>),
    /// It ended. The status is none for a command a signal stopped.
    Exit(Option<i32>),
}

/// What came of asking a language server about the text at a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HoverAnswer {
    /// What it says of the text, never empty, and whether it is written in Markdown.
    Docs { text: Box<str>, is_markdown: bool },
    /// It has nothing to say of it.
    Nothing,
    /// It could not be asked or could not answer, and why, in words for the user.
    Unavailable(Box<str>),
}

/// Everything that reaches the editor from outside: user actions, the terminal and files.
#[derive(Debug, Clone)]
pub enum Input {
    Action(Action),
    Resize(Area),
    Key(Key),
    /// What the file at `path` holds, which the editor asked for with `Output::Read`. `name`
    /// is what it was asked for by, which differs from `path` when a link was followed: it is
    /// what the user is shown, and which language the file is written in is the editor's to say
    /// from its ending. `line` is the one `Output::Read` carried, which the frontend sends back
    /// with the file, so the editor keeps nothing while it waits.
    File {
        path: FilePath,
        name: Box<Path>,
        bytes: Box<[u8]>,
        line: Option<usize>,
    },
    /// What the open file at `path` holds now, after it changed on the disk. A file without
    /// unsaved edits follows it, and one with them is left as it is and the user is told. What
    /// the editor wrote itself comes back this way too, and is no change. A file that isn't
    /// open is ignored.
    Changed {
        path: FilePath,
        bytes: Box<[u8]>,
    },
    /// The file at `path` does not exist on disk. Opening a new path starts an empty buffer;
    /// reopening a path that is already open keeps its existing text.
    Missing {
        path: FilePath,
        name: Box<Path>,
        line: Option<usize>,
    },
    /// The text of `Output::Save` is written. `path` is where it went, and the rest is what
    /// its `SaveTarget` says to carry back.
    Saved {
        path: FilePath,
        name: Box<Path>,
        from: Option<FilePath>,
        rope: Rope,
    },
    /// The file at `from` is now at `to`, moved by something outside the editor.
    Renamed {
        from: FilePath,
        to: FilePath,
    },
    /// A frame from `Output::Frame`, handed back once it is on screen so the editor can
    /// draw into it again.
    Drawn(Frame),
    /// What the editor asked for with `Output::Language`: the grammar of `tag`, if there is
    /// one, and how wide its text and its tabs are.
    Language {
        tag: LanguageTag,
        grammar: Option<GrammarFiles>,
        settings: LanguageSettings,
    },
    /// What the editor asked for with `Output::Grammar`: the grammar of `tag`, none when it has
    /// none. Unlike `Language` it says nothing of widths, and the editor doesn't take it for the
    /// answer to a file's language.
    Grammar {
        tag: LanguageTag,
        grammar: Option<GrammarFiles>,
    },
    /// What the editor can't tell for itself, since it never looks at the disk, so the
    /// frontend sends it first. `places` is the root it works in and the home. A root that
    /// isn't `is_trusted` has the editor ask the user, which is answered with `Output::Trust`
    /// when they pick.
    Start {
        places: Places,
        is_trusted: bool,
    },
    /// A new config, read by the frontend from wherever it is kept, to replace the one the
    /// editor has.
    Config(Box<Config>),
    /// A new theme, read by the frontend, to replace the one the editor draws with. Until one
    /// comes every cell is drawn in the terminal's own colors.
    Theme(Box<Theme>),
    /// Something to tell the user.
    Message(Message),
    /// How long the editor has run. The core has no clock, so this is all it knows of time. The
    /// frontend puts one at the front of every batch, and one when the time of `Output::Wake`
    /// comes.
    Tick(Duration),
    /// The lines the frontend found for search `id`, from `Output::Search`, one per line.
    SearchResults {
        id: u64,
        text: Box<str>,
    },
    /// What the frontend found for the preview `id`, from `Output::Preview`.
    Preview {
        id: u64,
        file: PreviewFile,
    },
    /// Directory listing in answer to `Output::ListDir`.
    DirEntries {
        path: Box<Path>,
        entries: Box<[DirEntry]>,
    },
    /// What happened to command `id`, from `Output::Shell`.
    Shell {
        id: u64,
        event: ShellEvent,
    },
    /// What the language server `key` is doing now.
    Server {
        key: ServerKey,
        state: ServerState,
    },
    /// What the language server `key` wrote to its log since the last, in whole lines: its
    /// error output and the messages it asks to have logged.
    ServerLog {
        key: ServerKey,
        text: Box<str>,
    },
    /// The answer to `Output::Hover` with the same `id`.
    Hover {
        id: u64,
        answer: HoverAnswer,
    },
    /// The answer to `Output::CodeActions` with the same `id`.
    CodeActions {
        id: u64,
        answer: ActionsAnswer,
    },
    /// The answer to `Output::Completion` with the same `id`.
    Completion {
        id: u64,
        answer: CompletionAnswer,
    },
    /// The answer to `Output::ResolveCompletion` with the same `id`, none when it couldn't be
    /// answered.
    CompletionResolved {
        id: u64,
        resolved: Option<Resolved>,
    },
    /// Everything the language server `server` now finds wrong with the file at `path`, which
    /// replaces what it said before, so an empty list clears it. `version` is the one of
    /// `Output::Document` the server looked at, none when it doesn't say. The positions are as
    /// the server gave them, counted in `unit`.
    Diagnostics {
        path: FilePath,
        server: Box<str>,
        version: Option<u64>,
        unit: Unit,
        items: Box<[Diagnostic]>,
    },
    /// Updates from the frontend's harness worker (store snapshots, live ACP events, errors).
    Harness(Box<HarnessInput>),
}

/// Snapshot of the external store for `Surface::Harness`.
#[derive(Debug, Clone)]
pub struct HarnessState {
    pub project: ProjectRecord,
    pub branch: Option<Box<str>>,
    pub runner: Box<str>,
    pub tasks: Box<[TaskRecord]>,
    pub inbox: Box<[InboxItem]>,
}

/// What the frontend's harness worker tells the editor.
#[derive(Debug, Clone)]
pub enum HarnessInput {
    /// Latest project, tasks, and user inbox loaded from the external store.
    State(Box<HarnessState>),
    /// One live ACP event from a running agent. `is_orchestra` distinguishes Orchestra turns from
    /// background task workers so task output never mixes into the Orchestra transcript.
    Event {
        run: RunId,
        is_orchestra: bool,
        event: HarnessEvent,
    },
    /// Live counts of active runs and active child subagents.
    Activity {
        active_runs: usize,
        active_subagents: usize,
    },
    /// Rendered Markdown preview for one task (`spec.md`, metadata, `result.md`).
    TaskPreview {
        task_id: Box<str>,
        markdown: Box<str>,
    },
    /// Grouped models and reasoning levels discovered from an ACP runner's `configOptions`.
    Models {
        runner: Box<str>,
        groups: Box<[ModelGroup]>,
    },
    /// A harness operation failed (git, store, or driver).
    Error(Box<str>),
}
