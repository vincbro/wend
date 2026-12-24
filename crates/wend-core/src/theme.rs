//! Reading a theme from the text of a theme file. The theme, its tags and the way it lays the
//! layers of a cell over each other are `wend_term::theme`; this is only the file format.

use toml_edit::de;
use wend_term::theme::Theme;

/// Reads a theme from the text of a theme file.
///
/// # Errors
///
/// Returns an error when the text isn't TOML, leaves a rule out or names one that isn't a tag.
pub fn parse(text: &str) -> Result<Theme, de::Error> {
    de::from_str(text)
}

#[cfg(test)]
mod tests {
    use wend_term::{
        style::{Color, Modifiers, Style},
        theme::{CursorDrawnBy, Look, Tag, Tier},
    };
    use wend_text::Mode;

    use super::*;
    use crate::diagnostics::Severity;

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

    #[test]
    fn a_theme_file_must_say_every_style() {
        assert!(
            parse("[keyword]\nforeground = \"#ff0000\"\n").is_err(),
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
        let theme = parse(&theme_of_every_rule()).unwrap();

        for tag in Tag::ALL {
            if composed_of(tag).is_some() {
                continue;
            }
            assert_eq!(theme.style(tag), rule_of(tag), "{}", tag.name());
        }
    }

    #[test]
    fn a_tag_that_is_two_rules_is_the_first_with_the_second_over_it() {
        let theme = parse(&theme_of_every_rule()).unwrap();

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

        assert!(parse(&file).is_err());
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
            .map(|(name, file)| (name, parse(file).unwrap()))
            .collect();
        themes.push(("every rule", parse(&theme_of_every_rule()).unwrap()));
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
