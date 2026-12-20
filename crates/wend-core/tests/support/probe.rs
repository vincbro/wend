//! A theme that draws every layer of a cell in a way of its own, so a test can tell from a drawn
//! frame what an element said a cell is. The content is the foreground, the line is dim, the
//! selection is a background by mode, the cursor is italic with a modifier more by mode, and a
//! diagnostic is the kind of underline.

#![allow(
    dead_code,
    reason = "the unit tests and the integration tests share this file and use different parts of it"
)]

use wend_core::{
    diagnostics::Severity,
    frame::Content,
    input::Mode,
    syntax::Highlight,
    theme::{CursorDrawnBy, Theme},
};
use wend_term::{
    frame::Cell,
    style::{Color, Modifiers, Style, Underline},
};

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
        line_number: foreground(Content::LineNumber),
        current_line_number: foreground(Content::CurrentLineNumber),
        marker: foreground(Content::Marker),
        border: foreground(Content::Border),
        status: foreground(Content::Status),
        status_normal: foreground(Content::StatusNormal),
        status_select: foreground(Content::StatusSelect),
        status_insert: foreground(Content::StatusInsert),
        error: foreground(Content::Error),
        info: foreground(Content::Info),
        warning: foreground(Content::Warning),
        diff_removed: foreground(Content::DiffRemoved),
        diff_added: foreground(Content::DiffAdded),
        diff_hunk: foreground(Content::DiffHunk),
        current_line: modifiers(Modifiers::DIM),
        diagnostic_error: underline(Underline::Line),
        diagnostic_warning: underline(Underline::Double),
        diagnostic_information: underline(Underline::Curly),
        diagnostic_hint: underline(Underline::Dotted),
        inline_error: foreground(Content::InlineError),
        inline_warning: foreground(Content::InlineWarning),
        inline_information: foreground(Content::InlineInformation),
        inline_hint: foreground(Content::InlineHint),
        hover_error: foreground(Content::HoverError),
        hover_warning: foreground(Content::HoverWarning),
        hover_information: foreground(Content::HoverInformation),
        hover_hint: foreground(Content::HoverHint),
        search_match: background(SEARCH_MATCH),
        selection: background(SELECTION),
        selection_select: background(SELECTION + 1),
        selection_insert: background(SELECTION + 2),
        cursor: modifiers(Modifiers::ITALIC),
        cursor_select: modifiers(Modifiers::STRIKETHROUGH),
        cursor_insert: modifiers(Modifiers::BOLD),
        attribute: foreground(Content::Text(Highlight::Attribute)),
        comment: foreground(Content::Text(Highlight::Comment)),
        constant: foreground(Content::Text(Highlight::Constant)),
        constructor: foreground(Content::Text(Highlight::Constructor)),
        emphasis: foreground(Content::Text(Highlight::Emphasis)),
        escape: foreground(Content::Text(Highlight::Escape)),
        function: foreground(Content::Text(Highlight::Function)),
        heading: foreground(Content::Text(Highlight::Heading)),
        keyword: foreground(Content::Text(Highlight::Keyword)),
        label: foreground(Content::Text(Highlight::Label)),
        link: foreground(Content::Text(Highlight::Link)),
        operator: foreground(Content::Text(Highlight::Operator)),
        property: foreground(Content::Text(Highlight::Property)),
        punctuation: foreground(Content::Text(Highlight::Punctuation)),
        raw: foreground(Content::Text(Highlight::Raw)),
        string: foreground(Content::Text(Highlight::String)),
        strong: foreground(Content::Text(Highlight::Strong)),
        type_name: foreground(Content::Text(Highlight::Type)),
        variable: foreground(Content::Text(Highlight::Variable)),
    }
}

/// The first background of the selection, which the modes add to.
const SELECTION: u8 = 100;

/// The background of a match of the search.
const SEARCH_MATCH: u8 = 99;

/// The foreground the probe theme gives `content`, none for plain text. Every variant says its
/// own number, so a new one is a compile error here and not a test that can't tell it apart.
fn foreground(content: Content) -> Option<Color> {
    let index = match content {
        Content::Plain => return None,
        Content::Text(highlight) => 100 + highlight_index(highlight),
        Content::LineNumber => 1,
        Content::CurrentLineNumber => 2,
        Content::Marker => 3,
        Content::Border => 4,
        Content::Status => 5,
        Content::InlineError => 6,
        Content::InlineWarning => 7,
        Content::InlineInformation => 8,
        Content::InlineHint => 9,
        Content::HoverError => 10,
        Content::HoverWarning => 11,
        Content::HoverInformation => 12,
        Content::HoverHint => 13,
        Content::StatusError => 14,
        Content::StatusWarning => 15,
        Content::StatusNormal => 16,
        Content::StatusSelect => 17,
        Content::StatusInsert => 18,
        Content::Error => 19,
        Content::Info => 20,
        Content::Warning => 21,
        Content::DiffRemoved => 22,
        Content::DiffAdded => 23,
        Content::DiffHunk => 24,
    };
    Some(Color::indexed(index))
}

fn highlight_index(highlight: Highlight) -> u8 {
    match highlight {
        Highlight::Attribute => 0,
        Highlight::Comment => 1,
        Highlight::Constant => 2,
        Highlight::Constructor => 3,
        Highlight::Emphasis => 4,
        Highlight::Escape => 5,
        Highlight::Function => 6,
        Highlight::Heading => 7,
        Highlight::Keyword => 8,
        Highlight::Label => 9,
        Highlight::Link => 10,
        Highlight::Operator => 11,
        Highlight::Property => 12,
        Highlight::Punctuation => 13,
        Highlight::Raw => 14,
        Highlight::String => 15,
        Highlight::Strong => 16,
        Highlight::Type => 17,
        Highlight::Variable => 18,
    }
}

/// Whether the probe theme drew `cell` as `content`.
#[must_use]
pub(crate) fn is_content(cell: &Cell, content: Content) -> bool {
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
pub(crate) fn content(cell: &Cell) -> Content {
    PLAIN_AND_NAMED
        .iter()
        .copied()
        .chain(HIGHLIGHTS.iter().copied().map(Content::Text))
        .find(|&content| is_content(cell, content))
        .expect("the probe theme draws every content in a color of its own")
}

/// Every content that isn't a highlight.
const PLAIN_AND_NAMED: &[Content] = &[
    Content::Plain,
    Content::LineNumber,
    Content::CurrentLineNumber,
    Content::Marker,
    Content::Border,
    Content::Status,
    Content::InlineError,
    Content::InlineWarning,
    Content::InlineInformation,
    Content::InlineHint,
    Content::HoverError,
    Content::HoverWarning,
    Content::HoverInformation,
    Content::HoverHint,
    Content::StatusError,
    Content::StatusWarning,
    Content::StatusNormal,
    Content::StatusSelect,
    Content::StatusInsert,
    Content::Error,
    Content::Info,
    Content::Warning,
    Content::DiffRemoved,
    Content::DiffAdded,
    Content::DiffHunk,
];

const HIGHLIGHTS: &[Highlight] = &[
    Highlight::Attribute,
    Highlight::Comment,
    Highlight::Constant,
    Highlight::Constructor,
    Highlight::Emphasis,
    Highlight::Escape,
    Highlight::Function,
    Highlight::Heading,
    Highlight::Keyword,
    Highlight::Label,
    Highlight::Link,
    Highlight::Operator,
    Highlight::Property,
    Highlight::Punctuation,
    Highlight::Raw,
    Highlight::String,
    Highlight::Strong,
    Highlight::Type,
    Highlight::Variable,
];
