//! How every layer of a cell is drawn. A theme says what each of them changes, as a `Style`
//! that leaves out what it doesn't change, and resolving a look lays the layers of the cell
//! over each other.

use std::str::FromStr;

use serde::Deserialize;
use toml_edit::de;
use wend_term::style::Style;

use crate::frame::Look;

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

impl FromStr for Theme {
    type Err = de::Error;

    /// Reads a theme from the text of a theme file.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        de::from_str(text)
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
    use wend_term::style::{Color, Modifiers};

    use super::*;
    use crate::{diagnostics::Severity, input::Mode};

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
            selected: Some(Mode::Normal.selection_tag()),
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
            selected: Some(Mode::Normal.selection_tag()),
            ..keyword()
        });

        assert_eq!(style.foreground, Some(RED), "the selection leaves it alone");
        assert_eq!(style.background, Some(BLUE));
        assert_eq!(style.modifiers, Modifiers::BOLD);
    }

    #[test]
    fn the_cursor_layers_over_the_selection() {
        let style = theme().resolve(Look {
            selected: Some(Mode::Normal.selection_tag()),
            cursor: Some(Mode::Normal.cursor_tag()),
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
        let cursor = |mode: Mode| {
            theme
                .resolve(Look {
                    cursor: Some(mode.cursor_tag()),
                    ..Look::default()
                })
                .background
        };
        let selection = |mode: Mode| {
            theme
                .resolve(Look {
                    selected: Some(mode.selection_tag()),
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
            cursor: Some(Mode::Normal.cursor_tag()),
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

    /// How `Theme::resolve` was written when the layers of a look were not tags, copied as it
    /// was, with the types of the look it read.
    mod before {
        use super::*;

        #[derive(Clone, Copy)]
        pub(super) struct OldLook {
            pub(super) content: Tag,
            pub(super) diagnostic: Option<Severity>,
            pub(super) line: bool,
            pub(super) selected: Option<Selected>,
            pub(super) cursor: Option<Mode>,
        }

        #[derive(Clone, Copy)]
        pub(super) enum Selected {
            Match,
            In(Mode),
        }

        fn in_mode(base: Style, mode: Mode, select: Style, insert: Style) -> Style {
            match mode {
                Mode::Normal => base,
                Mode::Select => base.over(select),
                Mode::Insert => base.over(insert),
            }
        }

        pub(super) fn resolve(theme: &Theme, look: OldLook) -> Style {
            let mut style = theme.plain.over(content(theme, look.content));
            if let Some(severity) = look.diagnostic {
                style = style.over(diagnostic(theme, severity));
            }
            if look.line {
                style = style.over(theme.current_line);
            }
            match look.selected {
                Some(Selected::In(mode)) => {
                    let [select, insert] = [theme.selection_select, theme.selection_insert];
                    style = style.over(in_mode(theme.selection, mode, select, insert));
                }
                Some(Selected::Match) => style = style.over(theme.search_match),
                None => {}
            }
            if let Some(mode) = look.cursor
                && theme.cursor_drawn_by == CursorDrawnBy::Wend
            {
                let [select, insert] = [theme.cursor_select, theme.cursor_insert];
                style = style.over(in_mode(theme.cursor, mode, select, insert));
            }
            style
        }

        fn diagnostic(theme: &Theme, severity: Severity) -> Style {
            match severity {
                Severity::Error => theme.diagnostic_error,
                Severity::Warning => theme.diagnostic_warning,
                Severity::Information => theme.diagnostic_information,
                Severity::Hint => theme.diagnostic_hint,
            }
        }

        fn content(theme: &Theme, content: Tag) -> Style {
            match content {
                Tag::Plain => Style::NONE,
                Tag::LineNumber => theme.line_number,
                Tag::CurrentLineNumber => theme.current_line_number,
                Tag::Marker => theme.marker,
                Tag::Border => theme.border,
                Tag::Suggestion => theme.suggestion,
                Tag::HoverError => theme.hover_error,
                Tag::HoverWarning => theme.hover_warning,
                Tag::HoverInformation => theme.hover_information,
                Tag::HoverHint => theme.hover_hint,
                Tag::Status => theme.status,
                Tag::StatusError => theme.status.over(theme.error),
                Tag::StatusWarning => theme.status.over(theme.warning),
                Tag::StatusNormal => theme.status.over(theme.status_normal),
                Tag::StatusSelect => theme.status.over(theme.status_select),
                Tag::StatusInsert => theme.status.over(theme.status_insert),
                Tag::DiffRemoved => theme.diff_removed,
                Tag::DiffAdded => theme.diff_added,
                Tag::DiffHunk => theme.diff_hunk,
                Tag::Error => theme.error,
                Tag::Info => theme.info,
                Tag::Warning => theme.warning,
                Tag::Attribute => theme.attribute,
                Tag::Comment => theme.comment,
                Tag::Constant => theme.constant,
                Tag::Constructor => theme.constructor,
                Tag::Emphasis => theme.emphasis,
                Tag::Escape => theme.escape,
                Tag::Function => theme.function,
                Tag::Heading => theme.heading,
                Tag::Keyword => theme.keyword,
                Tag::Label => theme.label,
                Tag::Link => theme.link,
                Tag::Operator => theme.operator,
                Tag::Property => theme.property,
                Tag::Punctuation => theme.punctuation,
                Tag::Raw => theme.raw,
                Tag::String => theme.string,
                Tag::Strong => theme.strong,
                Tag::TypeName => theme.type_name,
                Tag::Variable => theme.variable,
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
            }
        }
    }

    /// The tag of a look from what the old one said.
    fn new_look(old: before::OldLook) -> Look {
        Look {
            content: old.content,
            diagnostic: old.diagnostic.map(Severity::tag),
            line: old.line.then_some(Tag::CurrentLine),
            selected: old.selected.map(|selected| match selected {
                before::Selected::Match => Tag::SearchMatch,
                before::Selected::In(mode) => mode.selection_tag(),
            }),
            cursor: old.cursor.map(Mode::cursor_tag),
        }
    }

    /// The body of the rule of the tag at `index` of `Tag::ALL`, which no other rule has the same
    /// as: its own foreground, a background on half of them, and a set of modifiers and an
    /// underline on others.
    fn rule_body(index: usize) -> String {
        let byte = u8::try_from(index + 1).unwrap();
        let modifiers = ["bold", "dim", "italic", "underline", "strikethrough"];
        let mut lines = vec![
            format!("foreground = \"#{byte:02x}{byte:02x}{byte:02x}\""),
            format!(
                "modifiers = [\"{}\", \"{}\"]",
                modifiers[index % 5],
                modifiers[(index / 5) % 5]
            ),
        ];
        if index.is_multiple_of(2) {
            lines.push(format!("background = \"#{byte:02x}00{byte:02x}\""));
        }
        if index.is_multiple_of(3) {
            lines.push(String::from("underline = \"curly\""));
        }
        lines.join("\n") + "\n"
    }

    /// A theme file with a rule of its own for every rule of every tag.
    fn theme_of_every_rule() -> String {
        let rules: Vec<_> = Tag::ALL
            .into_iter()
            .enumerate()
            .filter(|&(_, tag)| !has_no_rule(tag))
            .map(|(index, tag)| format!("[{}]\n{}", tag.name(), rule_body(index)))
            .collect();
        format!("cursor_drawn_by = \"wend\"\n{}", rules.concat())
    }

    /// The status bar's count of errors and of warnings are two rules laid together.
    fn has_no_rule(tag: Tag) -> bool {
        matches!(tag, Tag::StatusError | Tag::StatusWarning)
    }

    /// The style of the rule of the name of `tag`, read from its text alone.
    fn rule_of(tag: Tag) -> Style {
        let index = Tag::ALL.iter().position(|&other| other == tag).unwrap();
        de::from_str(&rule_body(index)).unwrap()
    }

    /// The two tags whose rules are laid over each other as `style` says, for the tags that have
    /// two.
    fn composed_of(tag: Tag) -> Option<(Tag, Tag)> {
        match tag {
            Tag::StatusNormal | Tag::StatusSelect | Tag::StatusInsert => Some((Tag::Status, tag)),
            Tag::StatusError => Some((Tag::Status, Tag::Error)),
            Tag::StatusWarning => Some((Tag::Status, Tag::Warning)),
            Tag::SelectionSelect | Tag::SelectionInsert => Some((Tag::Selection, tag)),
            Tag::CursorSelect | Tag::CursorInsert => Some((Tag::Cursor, tag)),
            _ => None,
        }
    }

    #[test]
    fn every_tag_is_drawn_with_the_rule_of_its_name() {
        let theme: Theme = theme_of_every_rule().parse().unwrap();

        for tag in Tag::ALL {
            if composed_of(tag).is_some() {
                continue;
            }
            assert_eq!(theme.style(tag), rule_of(tag), "{}", tag.name());
        }
    }

    #[test]
    fn a_tag_that_is_two_rules_is_the_first_with_the_second_over_it() {
        let theme: Theme = theme_of_every_rule().parse().unwrap();

        for tag in Tag::ALL {
            let Some((base, over)) = composed_of(tag) else {
                continue;
            };
            let expected = rule_of(base).over(rule_of(over));
            assert_eq!(theme.style(tag), expected, "{}", tag.name());
        }
    }

    #[test]
    fn a_theme_file_cant_name_a_rule_that_is_not_a_tag() {
        let file = theme_of_every_rule() + "[no_such_rule]\nforeground = \"#ffffff\"\n";

        assert!(file.parse::<Theme>().is_err());
    }

    /// The themes the layers of a look are compared in: the ones of the files, which paint
    /// different layers, and one that gives every rule a style of its own.
    fn themes_of_files() -> Vec<(&'static str, Theme)> {
        let files = [
            ("default", include_str!("../../../themes/default.toml")),
            ("nord", include_str!("../../../themes/nord.toml")),
            (
                "solarized-light",
                include_str!("../../../themes/solarized-light.toml"),
            ),
            ("dracula", include_str!("../../../themes/dracula.toml")),
        ];
        let mut themes: Vec<_> = files
            .into_iter()
            .map(|(name, file)| (name, file.parse().unwrap()))
            .collect();
        themes.push(("every rule", theme_of_every_rule().parse().unwrap()));
        themes.push(("theme of the tests", theme()));
        themes
    }

    /// Every look in `looks` with each of `options` set by `set`.
    fn times<T: Copy, U: Copy>(looks: &[T], options: &[U], set: fn(T, U) -> T) -> Vec<T> {
        looks
            .iter()
            .flat_map(|&look| options.iter().map(move |&option| set(look, option)))
            .collect()
    }

    /// Every look there is: every content, a diagnostic of each severity or none, the line or
    /// not, a match or the selection in each mode or neither, and the cursor in each mode or none.
    fn every_old_look() -> Vec<before::OldLook> {
        let none = before::OldLook {
            content: Tag::Plain,
            diagnostic: None,
            line: false,
            selected: None,
            cursor: None,
        };
        let contents = Tag::ALL
            .into_iter()
            .filter(|tag| tag.tier() == Tier::Content)
            .map(|content| before::OldLook { content, ..none })
            .collect::<Vec<_>>();
        let diagnostics = [
            None,
            Some(Severity::Error),
            Some(Severity::Warning),
            Some(Severity::Information),
            Some(Severity::Hint),
        ];
        let selected = [
            None,
            Some(before::Selected::Match),
            Some(before::Selected::In(Mode::Normal)),
            Some(before::Selected::In(Mode::Select)),
            Some(before::Selected::In(Mode::Insert)),
        ];
        let cursors = [
            None,
            Some(Mode::Normal),
            Some(Mode::Select),
            Some(Mode::Insert),
        ];

        let looks = times(&contents, &diagnostics, |look, diagnostic| {
            before::OldLook { diagnostic, ..look }
        });
        let looks = times(&looks, &[false, true], |look, line| before::OldLook {
            line,
            ..look
        });
        let looks = times(&looks, &selected, |look, selected| before::OldLook {
            selected,
            ..look
        });
        times(&looks, &cursors, |look, cursor| before::OldLook {
            cursor,
            ..look
        })
    }

    #[test]
    fn a_look_of_tags_resolves_to_the_style_the_layers_gave_before_they_were_tags() {
        let looks = every_old_look();
        // 41 contents, 5 diagnostics, 2 lines, 5 selections, 4 cursors
        assert_eq!(looks.len(), 41 * 5 * 2 * 5 * 4);

        let themes = themes_of_files().into_iter().flat_map(|(name, theme)| {
            [CursorDrawnBy::Terminal, CursorDrawnBy::Wend].map(|cursor_drawn_by| {
                let theme = Theme {
                    cursor_drawn_by,
                    ..theme
                };
                (format!("{name}, {cursor_drawn_by:?}"), theme)
            })
        });

        for (name, theme) in themes {
            for old in &looks {
                assert_eq!(
                    theme.resolve(new_look(*old)),
                    before::resolve(&theme, *old),
                    "{name}: {:?} {:?} line {} {:?}",
                    old.content,
                    old.diagnostic,
                    old.line,
                    old.cursor
                );
            }
        }
    }
}
