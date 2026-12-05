use crate::{diagnostics::Severity, input::Mode, syntax::Highlight};

/// What a cell looks like, as layers drawn from the bottom up: the content, what is wrong with
/// it, the line the cursor is on over that, the selection over that, and the cursor over all of it.
///
/// The core only says which layers apply. The frontend's theme decides what each one
/// changes, so a selected keyword can keep its color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub content: Content,
    /// The worst of what a language server finds wrong with the grapheme in the cell.
    pub diagnostic: Option<Severity>,
    /// Set on every cell of the line the head is on, the blank cells to the end of each of its
    /// rows included.
    pub line: bool,
    /// The mode of the text box the selection belongs to, so a theme can color it by mode.
    pub selected: Option<Mode>,
    /// Set on every cell of the grapheme under the head, while `Frame::cursor` is the one
    /// position where that grapheme starts. It holds the mode of the text box the head is in.
    pub cursor: Option<Mode>,
}

/// The bottom layer: what the text in a cell is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Content {
    #[default]
    Plain,
    Text(Highlight),
    LineNumber,
    CurrentLineNumber,
    Marker,
    /// The lines around a floating pane.
    Border,
    /// The status bar, apart from its mode.
    Status,
    /// The message of an error after the end of its line, and likewise for the other
    /// severities.
    InlineError,
    InlineWarning,
    InlineInformation,
    InlineHint,
    /// The box under the cursor, for an error and likewise for the other severities.
    HoverError,
    HoverWarning,
    HoverInformation,
    HoverHint,
    /// The count of errors in the status bar, and likewise for warnings.
    StatusError,
    StatusWarning,
    /// The block of the status bar that names normal mode, and likewise for the others. They are
    /// variants of their own, since one that held a `Mode` would make every cell bigger.
    StatusNormal,
    StatusSelect,
    StatusInsert,
    /// A message that says something went wrong.
    Error,
    /// A message that says something went as the user asked.
    Info,
    /// A message that says something is not as it should be, and the editor goes on.
    Warning,
}

impl From<Content> for Style {
    /// A style of `content` alone, with no layer over it.
    fn from(content: Content) -> Self {
        Self {
            content,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_stays_five_bytes() {
        assert_eq!(
            size_of::<Style>(),
            5,
            "every cell of every frame carries one"
        );
    }
}
