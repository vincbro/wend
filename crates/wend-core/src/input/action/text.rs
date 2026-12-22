use crate::{
    input::Mode,
    text::{Direction, Motion},
};

/// What a text does with its text, its selection and its mode: everything a box does that
/// needs nothing around the text. Searching needs the prompt, so it is `TextBoxAction`'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAction {
    Motion(Motion),
    Mode(Mode),
    Insert(char),
    /// Inserts the character of the key that ran it, so a binding can type through the config.
    /// It does nothing when run without a key.
    InsertTyped,
    Delete,
    DeleteSelection,
    OpenLine,
    /// Opens a line above the cursor's line and puts the cursor on it.
    OpenLineAbove,
    /// Drops the selection down to the cursor, the end that moves.
    CollapseSelection,
    /// Drops the selection down to its first grapheme.
    CollapseStart,
    /// Drops the selection down to the place just after its last grapheme, where text added
    /// there follows the selection.
    CollapseEnd,
    /// Selects the screen row the head is on, a wrapped line one row at a time.
    SelectRow,
    Revert,
}

impl TextAction {
    /// The name a config gives this action, none for a character that is typed. The match
    /// has no catch-all, so an action added without a name doesn't compile.
    #[must_use]
    pub const fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::Motion(Motion::Horizontal(Direction::Backward)) => "left",
            Self::Motion(Motion::Horizontal(Direction::Forward)) => "right",
            Self::Motion(Motion::Vertical(Direction::Forward)) => "down",
            Self::Motion(Motion::Vertical(Direction::Backward)) => "up",
            Self::Motion(Motion::Word(Direction::Forward)) => "next_word",
            Self::Motion(Motion::Word(Direction::Backward)) => "previous_word",
            Self::Motion(Motion::Line(Direction::Backward)) => "line_start",
            Self::Motion(Motion::Line(Direction::Forward)) => "line_end",
            Self::Motion(Motion::Page(Direction::Forward)) => "page_down",
            Self::Motion(Motion::Page(Direction::Backward)) => "page_up",
            Self::Motion(Motion::File(Direction::Backward)) => "file_start",
            Self::Motion(Motion::File(Direction::Forward)) => "file_end",
            Self::Mode(Mode::Normal) => "normal_mode",
            Self::Mode(Mode::Select) => "select_mode",
            Self::Mode(Mode::Insert) => "insert_mode",
            Self::Insert('\n') => "insert_newline",
            Self::Insert('\t') => "insert_tab",
            Self::Insert(_) => return None,
            Self::InsertTyped => "insert_char",
            Self::Delete => "delete",
            Self::DeleteSelection => "delete_selection",
            Self::OpenLine => "open_line",
            Self::OpenLineAbove => "open_line_above",
            Self::CollapseSelection => "collapse_selection",
            Self::CollapseStart => "collapse_start",
            Self::CollapseEnd => "collapse_end",
            Self::SelectRow => "select_row",
            Self::Revert => "revert",
        })
    }

    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Motion(Motion::Horizontal(Direction::Backward)) => "one grapheme left",
            Self::Motion(Motion::Horizontal(Direction::Forward)) => "one grapheme right",
            Self::Motion(Motion::Vertical(Direction::Forward)) => "one row down",
            Self::Motion(Motion::Vertical(Direction::Backward)) => "one row up",
            Self::Motion(Motion::Word(Direction::Forward)) => "select the next word",
            Self::Motion(Motion::Word(Direction::Backward)) => "select the previous word",
            Self::Motion(Motion::Line(Direction::Backward)) => "start of the line",
            Self::Motion(Motion::Line(Direction::Forward)) => "end of the line",
            Self::Motion(Motion::Page(Direction::Forward)) => "last row on screen",
            Self::Motion(Motion::Page(Direction::Backward)) => "first row on screen",
            Self::Motion(Motion::File(Direction::Backward)) => "start of the file",
            Self::Motion(Motion::File(Direction::Forward)) => "end of the file",
            Self::Mode(Mode::Normal) => "normal mode",
            Self::Mode(Mode::Select) => "select mode",
            Self::Mode(Mode::Insert) => "insert mode",
            Self::Insert('\n') => "a line break",
            Self::Insert('\t') => "a tab",
            Self::Insert(_) => "a character",
            Self::InsertTyped => "the character of the key",
            Self::Delete => "delete the grapheme before the cursor",
            Self::DeleteSelection => "delete the selection",
            Self::OpenLine => "open a line below",
            Self::OpenLineAbove => "open a line above",
            Self::CollapseSelection => "drop the selection down to the cursor",
            Self::CollapseStart => "drop the selection down to its start",
            Self::CollapseEnd => "drop the selection down to just after its end",
            Self::SelectRow => "select the screen row the cursor is on",
            Self::Revert => "revert to the last save",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "left" => Self::Motion(Motion::Horizontal(Direction::Backward)),
            "right" => Self::Motion(Motion::Horizontal(Direction::Forward)),
            "down" => Self::Motion(Motion::Vertical(Direction::Forward)),
            "up" => Self::Motion(Motion::Vertical(Direction::Backward)),
            "next_word" => Self::Motion(Motion::Word(Direction::Forward)),
            "previous_word" => Self::Motion(Motion::Word(Direction::Backward)),
            "line_start" => Self::Motion(Motion::Line(Direction::Backward)),
            "line_end" => Self::Motion(Motion::Line(Direction::Forward)),
            "page_down" => Self::Motion(Motion::Page(Direction::Forward)),
            "page_up" => Self::Motion(Motion::Page(Direction::Backward)),
            "file_start" => Self::Motion(Motion::File(Direction::Backward)),
            "file_end" => Self::Motion(Motion::File(Direction::Forward)),
            "normal_mode" => Self::Mode(Mode::Normal),
            "select_mode" => Self::Mode(Mode::Select),
            "insert_mode" => Self::Mode(Mode::Insert),
            "insert_newline" => Self::Insert('\n'),
            "insert_tab" => Self::Insert('\t'),
            "insert_char" => Self::InsertTyped,
            "delete" => Self::Delete,
            "delete_selection" => Self::DeleteSelection,
            "open_line" => Self::OpenLine,
            "open_line_above" => Self::OpenLineAbove,
            "collapse_selection" => Self::CollapseSelection,
            "collapse_start" => Self::CollapseStart,
            "collapse_end" => Self::CollapseEnd,
            "select_row" => Self::SelectRow,
            "revert" => Self::Revert,
            _ => return None,
        })
    }
}
