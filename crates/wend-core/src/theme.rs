//! How every layer of a cell is drawn. A theme says what each of them changes, as a `Style`
//! that leaves out what it doesn't change, and resolving a look lays the layers of the cell
//! over each other.

use std::str::FromStr;

use serde::Deserialize;
use toml_edit::de;
use wend_term::style::Style;

use crate::{
    diagnostics::Severity,
    frame::{Content, Look, Selected},
    input::Mode,
    syntax::Highlight,
};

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
    /// The message after the end of a line with an error, and likewise for the other
    /// severities.
    pub inline_error: Style,
    pub inline_warning: Style,
    pub inline_information: Style,
    pub inline_hint: Style,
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

impl FromStr for Theme {
    type Err = de::Error;

    /// Reads a theme from the text of a theme file.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        de::from_str(text)
    }
}

/// The style of a layer in `mode`: `base` as it is in normal mode, with the style of the mode
/// laid over it in the others.
fn in_mode(base: Style, mode: Mode, select: Style, insert: Style) -> Style {
    match mode {
        Mode::Normal => base,
        Mode::Select => base.over(select),
        Mode::Insert => base.over(insert),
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
        inline_error: Style::NONE,
        inline_warning: Style::NONE,
        inline_information: Style::NONE,
        inline_hint: Style::NONE,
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
        let mut style = self.plain.over(self.content(look.content));
        if let Some(severity) = look.diagnostic {
            style = style.over(self.diagnostic(severity));
        }
        if look.line {
            style = style.over(self.current_line);
        }
        match look.selected {
            Some(Selected::In(mode)) => {
                let [select, insert] = [self.selection_select, self.selection_insert];
                style = style.over(in_mode(self.selection, mode, select, insert));
            }
            Some(Selected::Match) => style = style.over(self.search_match),
            None => {}
        }
        if let Some(mode) = look.cursor
            && self.cursor_drawn_by == CursorDrawnBy::Wend
        {
            let [select, insert] = [self.cursor_select, self.cursor_insert];
            style = style.over(in_mode(self.cursor, mode, select, insert));
        }
        style
    }

    fn diagnostic(&self, severity: Severity) -> Style {
        match severity {
            Severity::Error => self.diagnostic_error,
            Severity::Warning => self.diagnostic_warning,
            Severity::Information => self.diagnostic_information,
            Severity::Hint => self.diagnostic_hint,
        }
    }

    fn content(&self, content: Content) -> Style {
        match content {
            Content::Plain => Style::NONE,
            Content::Text(highlight) => self.highlight(highlight),
            Content::LineNumber => self.line_number,
            Content::CurrentLineNumber => self.current_line_number,
            Content::Marker => self.marker,
            Content::Border => self.border,
            Content::InlineError => self.inline_error,
            Content::InlineWarning => self.inline_warning,
            Content::InlineInformation => self.inline_information,
            Content::InlineHint => self.inline_hint,
            Content::HoverError => self.hover_error,
            Content::HoverWarning => self.hover_warning,
            Content::HoverInformation => self.hover_information,
            Content::HoverHint => self.hover_hint,
            Content::Status => self.status,
            Content::StatusError => self.status.over(self.error),
            Content::StatusWarning => self.status.over(self.warning),
            Content::StatusNormal => self.status.over(self.status_normal),
            Content::StatusSelect => self.status.over(self.status_select),
            Content::StatusInsert => self.status.over(self.status_insert),
            Content::DiffRemoved => self.diff_removed,
            Content::DiffAdded => self.diff_added,
            Content::DiffHunk => self.diff_hunk,
            Content::Error => self.error,
            Content::Info => self.info,
            Content::Warning => self.warning,
        }
    }

    fn highlight(&self, highlight: Highlight) -> Style {
        match highlight {
            Highlight::Attribute => self.attribute,
            Highlight::Comment => self.comment,
            Highlight::Constant => self.constant,
            Highlight::Constructor => self.constructor,
            Highlight::Emphasis => self.emphasis,
            Highlight::Escape => self.escape,
            Highlight::Function => self.function,
            Highlight::Heading => self.heading,
            Highlight::Keyword => self.keyword,
            Highlight::Label => self.label,
            Highlight::Link => self.link,
            Highlight::Operator => self.operator,
            Highlight::Property => self.property,
            Highlight::Punctuation => self.punctuation,
            Highlight::Raw => self.raw,
            Highlight::String => self.string,
            Highlight::Strong => self.strong,
            Highlight::Type => self.type_name,
            Highlight::Variable => self.variable,
        }
    }
}

#[cfg(test)]
mod tests {
    use wend_term::style::{Color, Modifiers};

    use super::*;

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
            content: Content::Text(Highlight::Keyword),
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
            line: true,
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
            selected: Some(Selected::In(Mode::Normal)),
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
            selected: Some(Selected::In(Mode::Normal)),
            ..keyword()
        });

        assert_eq!(style.foreground, Some(RED), "the selection leaves it alone");
        assert_eq!(style.background, Some(BLUE));
        assert_eq!(style.modifiers, Modifiers::BOLD);
    }

    #[test]
    fn the_cursor_layers_over_the_selection() {
        let style = theme().resolve(Look {
            selected: Some(Selected::In(Mode::Normal)),
            cursor: Some(Mode::Normal),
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
    fn the_cursor_and_the_selection_follow_the_mode_of_their_text_box() {
        let theme = Theme {
            cursor_insert: background(RED),
            cursor_select: Style::NONE,
            selection_select: background(RED),
            selection_insert: Style::NONE,
            ..theme()
        };
        let cursor = |mode| {
            theme
                .resolve(Look {
                    cursor: Some(mode),
                    ..Look::default()
                })
                .background
        };
        let selection = |mode| {
            theme
                .resolve(Look {
                    selected: Some(Selected::In(mode)),
                    ..Look::default()
                })
                .background
        };

        assert_eq!(cursor(Mode::Insert), Some(RED), "insert has its own cursor");
        assert_ne!(
            cursor(Mode::Normal),
            Some(RED),
            "normal uses the base style"
        );
        assert_eq!(
            cursor(Mode::Select),
            cursor(Mode::Normal),
            "select left its cursor alone"
        );
        assert_eq!(
            selection(Mode::Select),
            Some(RED),
            "select has its own selection"
        );
        assert_eq!(selection(Mode::Normal), Some(BLUE), "normal uses the base");
        assert_eq!(
            selection(Mode::Insert),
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
            cursor: Some(Mode::Normal),
            ..keyword()
        });

        assert_eq!(style, theme.resolve(keyword()));
    }

    #[test]
    fn a_theme_file_must_say_every_style() {
        assert!(
            "[keyword]\nforeground = \"#ff0000\"\n"
                .parse::<Theme>()
                .is_err(),
            "the other styles are missing"
        );
    }
}
