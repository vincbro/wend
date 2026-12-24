//! What the tests of the editor read a drawn frame back with: the probe theme of `wend-term`,
//! which draws every layer of a cell in a way of its own, and what it says as the editor's modes
//! and severities instead of tags.

#![allow(
    dead_code,
    reason = "the unit tests and the integration tests share this file and use different parts of it"
)]

use wend_core::{
    config::{Config, Millis},
    diagnostics::Severity,
};
#[allow(
    unused_imports,
    reason = "the unit tests and the integration tests read different ones of these"
)]
pub(crate) use wend_term::testing::probe::{
    content, draw, is_content, is_match, is_on_line, theme,
};
use wend_term::{frame::Cell, testing::probe, theme::Tag};
use wend_text::Mode;

/// `config`, but with its windows there as soon as they open and gone as soon as they close, so a
/// screen read right after one opens is how it settles, with no time to wait for.
#[must_use]
pub(crate) fn still(mut config: Config) -> Config {
    config.animation.open = Millis::new(0);
    config.animation.close = Millis::new(0);
    config
}

/// The mode of the selection the cell is in, none when it isn't selected.
#[must_use]
pub(crate) fn selected(cell: &Cell) -> Option<Mode> {
    probe::selected(cell).map(mode_of)
}

/// The mode of the text box the cursor is on the cell of, none when it isn't on it.
#[must_use]
pub(crate) fn cursor(cell: &Cell) -> Option<Mode> {
    probe::cursor(cell).map(mode_of)
}

/// The worst severity under the cell, none when nothing is wrong with it.
#[must_use]
pub(crate) fn diagnostic(cell: &Cell) -> Option<Severity> {
    probe::diagnostic(cell).map(|tag| match tag {
        Tag::DiagnosticError => Severity::Error,
        Tag::DiagnosticWarning => Severity::Warning,
        Tag::DiagnosticInformation => Severity::Information,
        Tag::DiagnosticHint => Severity::Hint,
        other => unreachable!("{other:?} is not a diagnostic"),
    })
}

/// The mode a selection or cursor tag is of.
fn mode_of(tag: Tag) -> Mode {
    match tag {
        Tag::Selection | Tag::Cursor => Mode::Normal,
        Tag::SelectionSelect | Tag::CursorSelect => Mode::Select,
        Tag::SelectionInsert | Tag::CursorInsert => Mode::Insert,
        other => unreachable!("{other:?} is not a selection or a cursor"),
    }
}
