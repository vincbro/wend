//! A theme that draws every layer of a cell in a way of its own, so a test can tell from a drawn
//! frame what an element said a cell is. The content is the foreground, the line is dim, the
//! selection is a background by mode, the cursor is italic with a modifier more by mode, and a
//! diagnostic is the kind of underline.

#![allow(
    dead_code,
    reason = "the unit tests and the integration tests share this file and use different parts of it"
)]

use wend_core::{
    config::{Config, Millis},
    diagnostics::Severity,
    frame::{Frame, Rect},
    input::Mode,
    layout::{Canvas, Element},
    theme::{CursorDrawnBy, Tag, Theme, Tier},
};
use wend_term::{
    frame::Cell,
    style::{Color, Modifiers, Style, Underline},
};

/// `config`, but with its windows there as soon as they open and gone as soon as they close, so a
/// screen read right after one opens is how it settles, with no time to wait for.
#[must_use]
pub(crate) fn still(mut config: Config) -> Config {
    config.animation.open = Millis::new(0);
    config.animation.close = Millis::new(0);
    config
}

/// Draws `element` into `rect` of a frame that is exactly as big, which gives a box in it the
/// size it takes keys at, as a draw of the editor does.
pub(crate) fn draw(element: &mut impl Element, rect: Rect) -> Frame {
    let mut frame = Frame::new(rect.area, None);
    let theme = theme();
    let mut canvas = Canvas::root(&mut frame, &theme);
    element.render(rect, &mut canvas);
    frame
}

/// What a test draws with to read the looks back.
#[must_use]
pub(crate) fn theme() -> Theme {
    let foreground = |content| Style {
        foreground: foreground(content),
        ..Style::NONE
    };
    let background = |index| Style {
        background: Some(Color::indexed(index)),
        ..Style::NONE
    };
    let modifiers = |modifiers| Style {
        modifiers,
        ..Style::NONE
    };
    let underline = |kind| Style {
        underline: Some(kind),
        ..Style::NONE
    };
    Theme {
        cursor_drawn_by: CursorDrawnBy::Wend,
        plain: Style::NONE,
        line_number: foreground(Tag::LineNumber),
        current_line_number: foreground(Tag::CurrentLineNumber),
        marker: foreground(Tag::Marker),
        border: foreground(Tag::Border),
        status: foreground(Tag::Status),
        status_normal: foreground(Tag::StatusNormal),
        status_select: foreground(Tag::StatusSelect),
        status_insert: foreground(Tag::StatusInsert),
        error: foreground(Tag::Error),
        info: foreground(Tag::Info),
        warning: foreground(Tag::Warning),
        diff_removed: foreground(Tag::DiffRemoved),
        diff_added: foreground(Tag::DiffAdded),
        diff_hunk: foreground(Tag::DiffHunk),
        current_line: modifiers(Modifiers::DIM),
        diagnostic_error: underline(Underline::Line),
        diagnostic_warning: underline(Underline::Double),
        diagnostic_information: underline(Underline::Curly),
        diagnostic_hint: underline(Underline::Dotted),
        suggestion: foreground(Tag::Suggestion),
        hover_error: foreground(Tag::HoverError),
        hover_warning: foreground(Tag::HoverWarning),
        hover_information: foreground(Tag::HoverInformation),
        hover_hint: foreground(Tag::HoverHint),
        search_match: background(SEARCH_MATCH),
        selection: background(SELECTION),
        selection_select: background(SELECTION + 1),
        selection_insert: background(SELECTION + 2),
        cursor: modifiers(Modifiers::ITALIC),
        cursor_select: modifiers(Modifiers::STRIKETHROUGH),
        cursor_insert: modifiers(Modifiers::BOLD),
        attribute: foreground(Tag::Attribute),
        comment: foreground(Tag::Comment),
        constant: foreground(Tag::Constant),
        constructor: foreground(Tag::Constructor),
        emphasis: foreground(Tag::Emphasis),
        escape: foreground(Tag::Escape),
        function: foreground(Tag::Function),
        heading: foreground(Tag::Heading),
        keyword: foreground(Tag::Keyword),
        label: foreground(Tag::Label),
        link: foreground(Tag::Link),
        operator: foreground(Tag::Operator),
        property: foreground(Tag::Property),
        punctuation: foreground(Tag::Punctuation),
        raw: foreground(Tag::Raw),
        string: foreground(Tag::String),
        strong: foreground(Tag::Strong),
        type_name: foreground(Tag::TypeName),
        variable: foreground(Tag::Variable),
    }
}

/// The first background of the selection, which the modes add to.
const SELECTION: u8 = 100;

/// The background of a match of the search.
const SEARCH_MATCH: u8 = 99;

/// The foreground the probe theme gives `content`, none for plain text. Every tag says its own
/// number, so a new one is a compile error here and not a test that can't tell it apart.
///
/// # Panics
///
/// If `content` is not of the content tier, which no foreground tells apart.
fn foreground(content: Tag) -> Option<Color> {
    let index = match content {
        Tag::Plain => return None,
        Tag::LineNumber => 1,
        Tag::CurrentLineNumber => 2,
        Tag::Marker => 3,
        Tag::Border => 4,
        Tag::Status => 5,
        Tag::Suggestion => 6,
        Tag::HoverError => 10,
        Tag::HoverWarning => 11,
        Tag::HoverInformation => 12,
        Tag::HoverHint => 13,
        Tag::StatusError => 14,
        Tag::StatusWarning => 15,
        Tag::StatusNormal => 16,
        Tag::StatusSelect => 17,
        Tag::StatusInsert => 18,
        Tag::Error => 19,
        Tag::Info => 20,
        Tag::Warning => 21,
        Tag::DiffRemoved => 22,
        Tag::DiffAdded => 23,
        Tag::DiffHunk => 24,
        Tag::Attribute => 100,
        Tag::Comment => 101,
        Tag::Constant => 102,
        Tag::Constructor => 103,
        Tag::Emphasis => 104,
        Tag::Escape => 105,
        Tag::Function => 106,
        Tag::Heading => 107,
        Tag::Keyword => 108,
        Tag::Label => 109,
        Tag::Link => 110,
        Tag::Operator => 111,
        Tag::Property => 112,
        Tag::Punctuation => 113,
        Tag::Raw => 114,
        Tag::String => 115,
        Tag::Strong => 116,
        Tag::TypeName => 117,
        Tag::Variable => 118,
        Tag::DiagnosticError
        | Tag::DiagnosticWarning
        | Tag::DiagnosticInformation
        | Tag::DiagnosticHint
        | Tag::CurrentLine
        | Tag::Selection
        | Tag::SelectionSelect
        | Tag::SelectionInsert
        | Tag::SearchMatch
        | Tag::Cursor
        | Tag::CursorSelect
        | Tag::CursorInsert => unreachable!("{content:?} is not content"),
    };
    Some(Color::indexed(index))
}

/// Whether the probe theme drew `cell` as `content`.
#[must_use]
pub(crate) fn is_content(cell: &Cell, content: Tag) -> bool {
    cell.style.foreground == foreground(content)
}

/// Whether the cell is on the line of the head.
#[must_use]
pub(crate) fn is_on_line(cell: &Cell) -> bool {
    cell.style.modifiers.contains(Modifiers::DIM)
}

/// The mode of the selection the cell is in, none when it isn't selected.
#[must_use]
pub(crate) fn selected(cell: &Cell) -> Option<Mode> {
    let background = cell.style.background?;
    [Mode::Normal, Mode::Select, Mode::Insert]
        .into_iter()
        .zip(SELECTION..)
        .find(|&(_, index)| background == Color::indexed(index))
        .map(|(mode, _)| mode)
}

/// Whether the cell is drawn as a match of the search.
#[must_use]
pub(crate) fn is_match(cell: &Cell) -> bool {
    cell.style.background == Some(Color::indexed(SEARCH_MATCH))
}

/// The mode of the text box the cursor is on the cell of, none when it isn't on it.
#[must_use]
pub(crate) fn cursor(cell: &Cell) -> Option<Mode> {
    let modifiers = cell.style.modifiers;
    if !modifiers.contains(Modifiers::ITALIC) {
        return None;
    }
    Some(if modifiers.contains(Modifiers::STRIKETHROUGH) {
        Mode::Select
    } else if modifiers.contains(Modifiers::BOLD) {
        Mode::Insert
    } else {
        Mode::Normal
    })
}

/// The worst severity under the cell, none when nothing is wrong with it.
#[must_use]
pub(crate) fn diagnostic(cell: &Cell) -> Option<Severity> {
    Some(match cell.style.underline? {
        Underline::Line => Severity::Error,
        Underline::Double => Severity::Warning,
        Underline::Curly => Severity::Information,
        Underline::Dotted => Severity::Hint,
        Underline::Dashed => return None,
    })
}

/// The content the probe theme drew `cell` as.
///
/// # Panics
///
/// If the cell wasn't drawn with the probe theme.
#[must_use]
pub(crate) fn content(cell: &Cell) -> Tag {
    Tag::ALL
        .into_iter()
        .filter(|tag| tag.tier() == Tier::Content)
        .find(|&content| is_content(cell, content))
        .expect("the probe theme draws every content in a color of its own")
}
