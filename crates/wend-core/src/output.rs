use std::{ops::Range, path::Path, time::Duration};

use crop::Rope;

use crate::{
    FilePath, actions::Problem, completion::Trigger, frame::Frame, input::action::SearchKind,
    syntax::LanguageTag,
};

/// What the editor asks of the frontend.
#[derive(Debug)]
pub enum Output {
    /// Asks the frontend to write `rope` to where `to` says. Copying a rope only shares its
    /// nodes, so the core never copies the text to save it. Each one is answered, with
    /// `Input::Saved` carrying `rope` back, or with `Failure::Write` when it can't be written.
    /// Only `Input::Saved` makes the document clean.
    Save {
        to: SaveTarget,
        rope: Rope,
    },
    /// Asks the frontend to read the file at `path`, as the user typed it from the root: links
    /// and `..` are still in it. It answers with `Input::File` carrying the same `line`, the one
    /// to put the cursor on once the file is shown.
    Read {
        path: Box<Path>,
        line: Option<usize>,
    },
    /// Tells the frontend what the document at `path` holds now, for a language server. The first
    /// one for a path opens it, and each one after it comes when the text or the language of the
    /// document changed since the last. While the document is open, `version` goes up with every
    /// change of the text and never down. After a `Close` of the path it may start again. `rope`
    /// is the whole text (a copy shares its nodes). It is sent before anything that depends on
    /// it, such as a write, and at the end of the batch that changed it, so what a server is told
    /// is never behind what is shown. A document with no path is never sent.
    Document {
        path: FilePath,
        language: Option<LanguageTag>,
        version: u64,
        rope: Rope,
    },
    /// The document at `path` is no longer one, since its file was renamed. A server that was
    /// told of it is told to close it, and the path may be told of again as a new document.
    Close {
        path: FilePath,
    },
    /// Asks what the language server says of the text at byte `at` of the document at `path`, as
    /// it is at `version`, which was told with `Document` before this. It is answered with
    /// `Input::Hover` carrying the same `id`, also when there is no server to ask or it stops
    /// before it answers. Only a server that runs and never answers leaves it unanswered.
    Hover {
        id: u64,
        path: FilePath,
        version: u64,
        at: usize,
    },
    /// Asks what the language server can do about the bytes `range` of the document at `path`, as
    /// it is at `version`, which was told with `Document` before this. `problems` are what is
    /// wrong in `range`, for the server to see what the user is looking at. It is answered with
    /// `Input::CodeActions` carrying the same `id`, also when there is no server to ask or it
    /// stops before it answers.
    CodeActions {
        id: u64,
        path: FilePath,
        version: u64,
        range: Range<usize>,
        problems: Box<[Problem]>,
    },
    /// Asks what the language server offers to put at byte `at` of the document at `path`, as it
    /// is at `version`, which was told with `Document` before this. `trigger` says why. It is
    /// answered with `Input::Completion` carrying the same `id`, also when there is no server to
    /// ask or it stops before it answers. A server that has no use for a `Trigger::Typed`
    /// character answers `Nothing`.
    Completion {
        id: u64,
        path: FilePath,
        version: u64,
        at: usize,
        trigger: Trigger,
    },
    /// Asks the server of the document at `path` to fill in what it left out of the completion
    /// item `raw`, which it gave. It is answered with `Input::CompletionResolved` carrying the
    /// same `id`, also when it can't be.
    ResolveCompletion {
        id: u64,
        path: FilePath,
        version: u64,
        raw: Box<str>,
    },
    /// The screen to draw. Send it back with `Input::Drawn` once it is drawn, the editor
    /// has no other frames to draw into.
    Frame(Frame),
    /// Asks for what the frontend knows of the language `tag`, which `path` is a file of: its
    /// grammar and how wide its text and tabs are. It answers with `Input::Language`. Until it
    /// does, the text is shown as plain text, at the default widths.
    Language {
        tag: LanguageTag,
        path: Box<Path>,
    },
    /// Asks for the grammar of the language `tag`, which text in another file is written in, such
    /// as a fenced block of Markdown. It answers with `Input::Grammar`, and nothing else is asked
    /// of it: no file, so no widths.
    Grammar {
        tag: LanguageTag,
    },
    /// Asks the frontend to find what matches `query` of the kind `kind`, which it answers with
    /// `Input::SearchResults` carrying the same `id`. The editor counts the searches, and drops
    /// an answer to one that a newer search has replaced.
    Search {
        id: u64,
        kind: SearchKind,
        query: Box<str>,
    },
    /// Asks the frontend for the text of the file at the absolute `path`, to show and not to
    /// open. It answers with `Input::Preview` carrying the same `id`. A newer one replaces it, so
    /// one that is replaced before it is read needs no answer.
    Preview {
        id: u64,
        path: Box<Path>,
    },
    /// Asks the frontend to run `command` with the shell and send what it prints, and
    /// then how it ended, as `Input::Shell` carrying the same `id`. It sends at most
    /// `SHELL_OUTPUT_LIMIT` bytes, and stops the command after them.
    Shell {
        id: u64,
        command: Box<str>,
    },
    /// Asks the frontend to stop the command `id` and what it started, since nobody reads its
    /// output any more.
    ShellStop {
        id: u64,
    },
    /// What the user picked when asked whether `folder` is trusted, by `Input::Start` or the
    /// `trust` command. What a folder that isn't trusted may do is the frontend's to hold to.
    Trust {
        folder: Box<Path>,
        trusted: bool,
    },
    /// Asks for an `Input::Tick` once the editor has run this long, if nothing sends one sooner.
    /// It replaces what was asked before. With nothing waiting for time, nothing is asked.
    Wake(Duration),
    Quit,
}

/// Where `Output::Save` writes.
#[derive(Debug)]
pub enum SaveTarget {
    /// The file of the document, which is resolved already. `Input::Saved` carries `path` back
    /// both as where it went and as `from`, and `name` as it is.
    Own { path: FilePath, name: Box<Path> },
    /// A path the user typed, which the frontend has to resolve first. One that resolves to
    /// one of `taken`, the other open documents, is not written. `Input::Saved` carries `from`
    /// back, the path of the document the text is of, and `path` as the name.
    Typed {
        path: Box<Path>,
        taken: Box<[FilePath]>,
        from: Option<FilePath>,
    },
}

/// The most bytes of output the editor keeps from a command, which the frontend stops it at.
/// Without it a command that never ends, such as `yes`, would fill the memory.
pub const SHELL_OUTPUT_LIMIT: usize = 64 << 20;
