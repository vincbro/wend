use wend_term::theme::Tag;

/// Decides how keys are read: as commands, as commands that extend the selection, or as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    /// Works like normal, except motions extend the selection instead of moving it.
    Select,
    Insert,
}

impl Mode {
    /// The tag of the selection in a text box in this mode.
    #[must_use]
    pub const fn selection_tag(self) -> Tag {
        match self {
            Self::Normal => Tag::Selection,
            Self::Select => Tag::SelectionSelect,
            Self::Insert => Tag::SelectionInsert,
        }
    }

    /// The tag of the cursor in a text box in this mode.
    #[must_use]
    pub const fn cursor_tag(self) -> Tag {
        match self {
            Self::Normal => Tag::Cursor,
            Self::Select => Tag::CursorSelect,
            Self::Insert => Tag::CursorInsert,
        }
    }
}
