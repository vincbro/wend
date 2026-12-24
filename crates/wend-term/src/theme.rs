//! How every layer of a cell is drawn. A theme says what each of them changes, as a `Style`
//! that leaves out what it doesn't change, and resolving a look lays the layers of the cell
//! over each other.

use serde::Deserialize;

use crate::style::Style;

mod look;
pub use look::Look;
mod tag;
pub use tag::{Tag, Tier};

/// Who draws the cursor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorDrawnBy {
    /// The terminal shows its own cursor, in the shape and color it is set up with.
    #[default]
    Terminal,
    /// wend colors the cell, with the `cursor` rules, and the terminal's cursor is hidden.
    Wend,
}

/// Decides how every layer of a cell is drawn. A theme file says every rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    #[serde(default)]
    pub cursor_drawn_by: CursorDrawnBy,
    /// The bottom of every cell, so it sets both colors.
    pub plain: Style,
    pub line_number: Style,
    pub current_line_number: Style,
    pub marker: Style,
    pub border: Style,
    /// The status bar, apart from the block of the mode.
    pub status: Style,
    /// The block that names the mode, over `status`, and likewise for the other modes.
    pub status_normal: Style,
    pub status_select: Style,
    pub status_insert: Style,
    /// A line a preview says a change takes away, one it puts in, and the line that says where.
    pub diff_removed: Style,
    pub diff_added: Style,
    pub diff_hunk: Style,
    pub error: Style,
    pub info: Style,
    pub warning: Style,
    pub current_line: Style,
    /// What is under text that has an error, and likewise for the other severities.
    pub diagnostic_error: Style,
    pub diagnostic_warning: Style,
    pub diagnostic_information: Style,
    pub diagnostic_hint: Style,
    /// The ghost text of a completion, what taking it would put at the cursor.
    pub suggestion: Style,
    /// The text and the border of the box under the cursor for an error, and likewise for the
    /// other severities.
    pub hover_error: Style,
    pub hover_warning: Style,
    pub hover_information: Style,
    pub hover_hint: Style,
    /// What the search's query matches, apart from what of it is selected.
    pub search_match: Style,
    pub selection: Style,
    /// What select mode changes in the selection, over `selection`.
    #[serde(default)]
    pub selection_select: Style,
    /// What insert mode changes in the selection, over `selection`.
    #[serde(default)]
    pub selection_insert: Style,
    pub cursor: Style,
    /// What select mode changes in the cursor, over `cursor`.
    #[serde(default)]
    pub cursor_select: Style,
    /// What insert mode changes in the cursor, over `cursor`.
    #[serde(default)]
    pub cursor_insert: Style,

    pub attribute: Style,
    pub comment: Style,
    pub constant: Style,
    pub constructor: Style,
    pub emphasis: Style,
    pub escape: Style,
    pub function: Style,
    pub heading: Style,
    pub keyword: Style,
    pub label: Style,
    pub link: Style,
    pub operator: Style,
    pub property: Style,
    pub punctuation: Style,
    pub raw: Style,
    pub string: Style,
    pub strong: Style,
    pub type_name: Style,
    pub variable: Style,
}

impl Default for Theme {
    /// A theme that changes nothing, so every cell is drawn in the terminal's own colors.
    fn default() -> Self {
        Self::PLAIN
    }
}

impl Theme {
    /// A theme that changes nothing.
    pub const PLAIN: Self = Self {
        cursor_drawn_by: CursorDrawnBy::Terminal,
        plain: Style::NONE,
        line_number: Style::NONE,
        current_line_number: Style::NONE,
        marker: Style::NONE,
        border: Style::NONE,
        status: Style::NONE,
        status_normal: Style::NONE,
        status_select: Style::NONE,
        status_insert: Style::NONE,
        error: Style::NONE,
        info: Style::NONE,
        warning: Style::NONE,
        current_line: Style::NONE,
        diagnostic_error: Style::NONE,
        diagnostic_warning: Style::NONE,
        diagnostic_information: Style::NONE,
        diagnostic_hint: Style::NONE,
        suggestion: Style::NONE,
        diff_removed: Style::NONE,
        diff_added: Style::NONE,
        diff_hunk: Style::NONE,
        hover_error: Style::NONE,
        hover_warning: Style::NONE,
        hover_information: Style::NONE,
        hover_hint: Style::NONE,
        search_match: Style::NONE,
        selection: Style::NONE,
        selection_select: Style::NONE,
        selection_insert: Style::NONE,
        cursor: Style::NONE,
        cursor_select: Style::NONE,
        cursor_insert: Style::NONE,
        attribute: Style::NONE,
        comment: Style::NONE,
        constant: Style::NONE,
        constructor: Style::NONE,
        emphasis: Style::NONE,
        escape: Style::NONE,
        function: Style::NONE,
        heading: Style::NONE,
        keyword: Style::NONE,
        label: Style::NONE,
        link: Style::NONE,
        operator: Style::NONE,
        property: Style::NONE,
        punctuation: Style::NONE,
        raw: Style::NONE,
        string: Style::NONE,
        strong: Style::NONE,
        type_name: Style::NONE,
        variable: Style::NONE,
    };

    /// Turns what a cell is into how it is drawn: the content over the plain text, then what
    /// is wrong with it, then the current line, then the selection or a match of the search,
    /// then the cursor.
    #[must_use]
    pub fn resolve(&self, look: Look) -> Style {
        let mut style = self.plain.over(self.style(look.content));
        if let Some(tag) = look.diagnostic {
            style = style.over(self.style(tag));
        }
        if let Some(tag) = look.line {
            style = style.over(self.style(tag));
        }
        if let Some(tag) = look.selected {
            style = style.over(self.style(tag));
        }
        if let Some(tag) = look.cursor
            && self.cursor_drawn_by == CursorDrawnBy::Wend
        {
            style = style.over(self.style(tag));
        }
        style
    }

    /// How `tag` is drawn on its own: its rule, and for the tags that are a rule laid over
    /// another, the two together. These are the status bar's blocks and counts over `status`,
    /// and the selection and the cursor in select and insert mode over their normal mode.
    #[must_use]
    pub fn style(&self, tag: Tag) -> Style {
        match tag {
            Tag::Plain => self.plain,
            Tag::LineNumber => self.line_number,
            Tag::CurrentLineNumber => self.current_line_number,
            Tag::Marker => self.marker,
            Tag::Border => self.border,
            Tag::Status => self.status,
            Tag::StatusNormal => self.status.over(self.status_normal),
            Tag::StatusSelect => self.status.over(self.status_select),
            Tag::StatusInsert => self.status.over(self.status_insert),
            Tag::StatusError => self.status.over(self.error),
            Tag::StatusWarning => self.status.over(self.warning),
            Tag::DiffRemoved => self.diff_removed,
            Tag::DiffAdded => self.diff_added,
            Tag::DiffHunk => self.diff_hunk,
            Tag::Error => self.error,
            Tag::Info => self.info,
            Tag::Warning => self.warning,
            Tag::HoverError => self.hover_error,
            Tag::HoverWarning => self.hover_warning,
            Tag::HoverInformation => self.hover_information,
            Tag::HoverHint => self.hover_hint,
            Tag::Suggestion => self.suggestion,
            Tag::Attribute => self.attribute,
            Tag::Comment => self.comment,
            Tag::Constant => self.constant,
            Tag::Constructor => self.constructor,
            Tag::Emphasis => self.emphasis,
            Tag::Escape => self.escape,
            Tag::Function => self.function,
            Tag::Heading => self.heading,
            Tag::Keyword => self.keyword,
            Tag::Label => self.label,
            Tag::Link => self.link,
            Tag::Operator => self.operator,
            Tag::Property => self.property,
            Tag::Punctuation => self.punctuation,
            Tag::Raw => self.raw,
            Tag::String => self.string,
            Tag::Strong => self.strong,
            Tag::TypeName => self.type_name,
            Tag::Variable => self.variable,
            Tag::DiagnosticError => self.diagnostic_error,
            Tag::DiagnosticWarning => self.diagnostic_warning,
            Tag::DiagnosticInformation => self.diagnostic_information,
            Tag::DiagnosticHint => self.diagnostic_hint,
            Tag::CurrentLine => self.current_line,
            Tag::Selection => self.selection,
            Tag::SelectionSelect => self.selection.over(self.selection_select),
            Tag::SelectionInsert => self.selection.over(self.selection_insert),
            Tag::SearchMatch => self.search_match,
            Tag::Cursor => self.cursor,
            Tag::CursorSelect => self.cursor.over(self.cursor_select),
            Tag::CursorInsert => self.cursor.over(self.cursor_insert),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{Color, Modifiers};

    const RED: Color = Color::rgb(255, 0, 0);
    const BLUE: Color = Color::rgb(0, 0, 255);
    const GREY: Color = Color::rgb(90, 90, 90);
    const BLACK: Color = Color::rgb(0, 0, 0);

    fn foreground(color: Color) -> Style {
        Style {
            foreground: Some(color),
            ..Style::NONE
        }
    }

    fn background(color: Color) -> Style {
        Style {
            background: Some(color),
            ..Style::NONE
        }
    }

    fn with(style: Style, modifiers: Modifiers) -> Style {
        Style {
            modifiers: style.modifiers.union(modifiers),
            ..style
        }
    }

    /// A theme with a plain grey on black, a bold red keyword, a blue selection and an
    /// underlined cursor.
    fn theme() -> Theme {
        Theme {
            cursor_drawn_by: CursorDrawnBy::Wend,
            plain: Style {
                foreground: Some(GREY),
                background: Some(BLACK),
                ..Style::NONE
            },
            keyword: with(foreground(RED), Modifiers::BOLD),
            selection: background(BLUE),
            cursor: with(Style::NONE, Modifiers::UNDERLINE),
            ..Theme::PLAIN
        }
    }

    fn keyword() -> Look {
        Look {
            content: Tag::Keyword,
            ..Look::default()
        }
    }

    #[test]
    fn plain_text_is_drawn_in_the_plain_colors() {
        let style = theme().resolve(Look::default());

        assert_eq!(style.foreground, Some(GREY));
        assert_eq!(style.background, Some(BLACK));
        assert_eq!(style.modifiers, Modifiers::NONE);
    }

    #[test]
    fn a_theme_that_changes_nothing_leaves_every_cell_in_the_terminals_colors() {
        assert_eq!(Theme::default().resolve(keyword()), Style::NONE);
    }

    #[test]
    fn a_highlight_adds_its_color_and_modifiers_to_the_plain_text() {
        let style = theme().resolve(keyword());

        assert_eq!(style.foreground, Some(RED));
        assert_eq!(style.background, Some(BLACK), "the style left it out");
        assert_eq!(style.modifiers, Modifiers::BOLD);
    }

    #[test]
    fn the_current_line_goes_over_the_content_and_under_the_selection() {
        let theme = Theme {
            current_line: background(RED),
            ..theme()
        };
        let on_line = Look {
            line: Some(Tag::CurrentLine),
            ..keyword()
        };

        let style = theme.resolve(on_line);
        assert_eq!(style.background, Some(RED), "the line's background");
        assert_eq!(
            style.foreground,
            Some(RED),
            "and the keyword keeps its color"
        );

        let selected = theme.resolve(Look {
            selected: Some(Tag::Selection),
            ..on_line
        });
        assert_eq!(
            selected.background,
            Some(BLUE),
            "the selection goes over the line"
        );
    }

    #[test]
    fn a_selected_keyword_keeps_its_color_and_gets_the_selection_background() {
        let style = theme().resolve(Look {
            selected: Some(Tag::Selection),
            ..keyword()
        });

        assert_eq!(style.foreground, Some(RED), "the selection leaves it alone");
        assert_eq!(style.background, Some(BLUE));
        assert_eq!(style.modifiers, Modifiers::BOLD);
    }

    #[test]
    fn the_cursor_layers_over_the_selection() {
        let style = theme().resolve(Look {
            selected: Some(Tag::Selection),
            cursor: Some(Tag::Cursor),
            ..keyword()
        });

        assert_eq!(
            style.background,
            Some(BLUE),
            "the cursor style has no background"
        );
        assert_eq!(
            style.modifiers,
            Modifiers::BOLD.union(Modifiers::UNDERLINE),
            "each layer adds its own"
        );
    }

    #[test]
    fn the_cursor_and_the_selection_of_a_mode_are_laid_over_the_normal_ones() {
        let theme = Theme {
            cursor_insert: background(RED),
            cursor_select: Style::NONE,
            selection_select: background(RED),
            selection_insert: Style::NONE,
            ..theme()
        };
        let cursor = |tag: Tag| {
            theme
                .resolve(Look {
                    cursor: Some(tag),
                    ..Look::default()
                })
                .background
        };
        let selection = |tag: Tag| {
            theme
                .resolve(Look {
                    selected: Some(tag),
                    ..Look::default()
                })
                .background
        };

        assert_eq!(
            cursor(Tag::CursorInsert),
            Some(RED),
            "insert has its own cursor"
        );
        assert_ne!(cursor(Tag::Cursor), Some(RED), "normal uses the base style");
        assert_eq!(
            cursor(Tag::CursorSelect),
            cursor(Tag::Cursor),
            "select left its cursor alone"
        );
        assert_eq!(
            selection(Tag::SelectionSelect),
            Some(RED),
            "select has its own selection"
        );
        assert_eq!(
            selection(Tag::Selection),
            Some(BLUE),
            "normal uses the base"
        );
        assert_eq!(
            selection(Tag::SelectionInsert),
            Some(BLUE),
            "insert left its selection alone"
        );
    }

    #[test]
    fn a_cursor_the_terminal_draws_leaves_its_cell_alone() {
        let theme = Theme {
            cursor_drawn_by: CursorDrawnBy::Terminal,
            ..theme()
        };

        let style = theme.resolve(Look {
            cursor: Some(Tag::Cursor),
            ..keyword()
        });

        assert_eq!(style, theme.resolve(keyword()));
    }
}
