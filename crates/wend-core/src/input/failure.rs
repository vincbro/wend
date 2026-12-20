use std::path::Path;

use crate::syntax::LanguageTag;

/// What the frontend failed to do, which the editor shows to the user and recovers from.
///
/// The reason is the frontend's own words for it, since only it knows why.
#[derive(Debug, Clone, thiserror::Error)]
pub enum Failure {
    /// The file the editor asked to read, with `Output::Read`, could not be read.
    #[error("failed to read {}: {reason}", path.display())]
    Read { path: Box<Path>, reason: Box<str> },
    /// The file the editor asked to write, with `Output::Save`, could not be written.
    #[error("failed to write {}: {reason}", path.display())]
    Write { path: Box<Path>, reason: Box<str> },
    /// The grammar the editor asked for, with `Output::Language`, could not be found.
    #[error("no grammar for {}: {reason}", tag.as_str())]
    Language { tag: LanguageTag, reason: Box<str> },
    /// What a language says about its text, which the frontend works out for `Output::Language`,
    /// could not be. The editor keeps its default.
    #[error("settings of {}: {reason}", tag.as_str())]
    Settings { tag: LanguageTag, reason: Box<str> },
    /// The search `id`, asked for with `Output::Search`, could not be run.
    #[error("search failed: {reason}")]
    Search { id: u64, reason: Box<str> },
    /// The config or the theme the frontend read is wrong, so it uses the defaults instead.
    #[error("config problem: {reason}")]
    Config { reason: Box<str> },
    /// The command `id`, asked for with `Output::Shell`, could not be started.
    #[error("cannot run the command: {reason}")]
    Shell { id: u64, reason: Box<str> },
    /// What the user picked about trust could not be saved, so it only holds until the end.
    #[error("cannot save what is trusted: {reason}")]
    Trust { reason: Box<str> },
    /// The frontend can't watch the open files for changes, so the ones that change on the
    /// disk stay as they were until they are read again.
    #[error("cannot watch for changes: {reason}")]
    Watch { reason: Box<str> },
}
