//! What a text box is asked to do.

use wend_text::{TextAction, text::Direction};

/// What a text box does: what its text does, and searching, which needs the prompt and the
/// matches that a text knows nothing of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextBoxAction {
    Text(TextAction),
    /// Selects the next or previous match of the query the box was given, wrapping around the
    /// text.
    Match(Direction),
    /// Opens the prompt that searches the text, which only a box that can be searched does.
    Find,
}

impl TextBoxAction {
    /// The name a config gives this action, none for a character that is typed. The match
    /// has no catch-all, so an action added without a name doesn't compile.
    #[must_use]
    pub const fn name(self) -> Option<&'static str> {
        match self {
            Self::Text(action) => action.name(),
            Self::Match(Direction::Forward) => Some("next_match"),
            Self::Match(Direction::Backward) => Some("previous_match"),
            Self::Find => Some("find"),
        }
    }

    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Text(action) => action.description(),
            Self::Match(Direction::Forward) => "select the next match",
            Self::Match(Direction::Backward) => "select the previous match",
            Self::Find => "search the text",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "next_match" => Some(Self::Match(Direction::Forward)),
            "previous_match" => Some(Self::Match(Direction::Backward)),
            "find" => Some(Self::Find),
            _ => TextAction::from_name(name).map(Self::Text),
        }
    }
}
