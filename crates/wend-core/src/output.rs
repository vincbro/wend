use std::path::Path;

use crop::Rope;

use crate::{frame::Frame, input::action::SearchKind, syntax::LanguageTag};

/// What the editor asks of the frontend.
#[derive(Debug)]
pub enum Output {
    /// Asks the frontend to write `rope` to `path`. Copying a rope only shares its nodes, so
    /// the core never copies the text to save it.
    Write {
        path: Box<Path>,
        rope: Rope,
    },
    /// Asks the frontend to read the file at `path`, which it answers with `Input::File`
    /// carrying the same `line`, the one to put the cursor on once the file is shown.
    Read {
        path: Box<Path>,
        line: Option<usize>,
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
    /// Asks the frontend to run `command` with the shell and send what it prints as
    /// `Input::ShellOutput` carrying the same `id`, then `Input::ShellExit`. It sends at most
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
    Quit,
}

/// The most bytes of output the editor keeps from a command, which the frontend stops it at.
/// Without it a command that never ends, such as `yes`, would fill the memory.
pub const SHELL_OUTPUT_LIMIT: usize = 64 << 20;
