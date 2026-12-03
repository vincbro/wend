//! What language servers say is wrong with the files, as the frontend hands it to the editor.

/// What the columns of a `Position` count, which each server picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Utf8,
    Utf16,
}

/// A place in a text as a server gives it. Nothing says it is inside the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// Counted from 0.
    pub line: u32,
    /// How far into the line, in the `Unit` of the list.
    pub column: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub start: Position,
    pub end: Position,
    pub severity: Severity,
    pub message: Box<str>,
    /// Who found it, such as `rustc` or `clippy`.
    pub source: Option<Box<str>>,
    pub code: Option<Box<str>>,
}
