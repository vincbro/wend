use std::path::Path;

use crate::{
    config::{Config, LanguageSettings},
    frame::{Area, Frame},
    input::{action::Action, key::Key},
    places::Places,
    syntax::LanguageTag,
};

pub mod action;
mod error;
pub use error::{Error, Result};
mod failure;
pub use failure::Failure;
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

/// Everything that reaches the editor from outside: user actions, the terminal and files.
#[derive(Debug, Clone)]
pub enum Input {
    Action(Action),
    Resize(Area),
    Key(Key),
    /// What the file at `path` holds now, whether the editor asked for it or it changed. Which
    /// language it is written in is the editor's to say, from the endings in the config. The
    /// `path` is absolute and normal, the one `Output::Read` asked for or the frontend watches,
    /// since the editor only reads the paths the user types, never the ones it is given. `line`
    /// is the one `Output::Read` carried, which the frontend sends back with the file, so the
    /// editor keeps nothing while it waits.
    File {
        path: Box<Path>,
        bytes: Box<[u8]>,
        line: Option<usize>,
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
    /// Where the editor is in the file system: the root it works in and the home. The frontend
    /// sends it first, since the editor never looks at the disk and so can't tell.
    Places(Places),
    /// Asks the user whether the folder of `Places` is trusted, which is answered with
    /// `Output::Trust` when they pick.
    AskTrust,
    /// A new config, read by the frontend from wherever it is kept, to replace the one the
    /// editor has.
    Config(Box<Config>),
    /// Something the frontend was asked to do and could not. The editor says so in the status bar
    /// and goes on, and a frontend reports every failure this way, not by exiting.
    Failed(Failure),
    /// The lines the frontend found for search `id`, from `Output::Search`, one per line.
    SearchResults {
        id: u64,
        text: Box<str>,
    },
    /// The next text command `id`, from `Output::Shell`, printed, on its output and its error
    /// output together, in the order it came.
    ShellOutput {
        id: u64,
        text: Box<str>,
    },
    /// The command `id` ended. The status is none for a command a signal stopped.
    ShellExit {
        id: u64,
        status: Option<i32>,
    },
}
