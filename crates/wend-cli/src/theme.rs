//! The themes that ship with wend, which `build.rs` lists from the repo's `themes` folder.

use wend_core::theme::Theme;

/// The themes that ship with wend: every file in the repo's `themes` folder, listed by
/// `build.rs` and sorted by name.
const BUILT_IN: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/themes.rs"));

pub(crate) fn built_in_names() -> impl Iterator<Item = &'static str> {
    BUILT_IN.iter().map(|(name, _)| *name)
}

pub(crate) fn built_in_text(name: &str) -> Option<&'static str> {
    let (_, text) = BUILT_IN.iter().find(|(known, _)| *known == name)?;
    Some(text)
}

/// The built-in theme called `name`.
///
/// # Panics
/// When a built-in theme file doesn't parse, which the tests rule out.
#[must_use]
pub(crate) fn built_in(name: &str) -> Option<Theme> {
    let text = built_in_text(name)?;
    Some(
        text.parse()
            .expect("every built-in theme file is a valid theme"),
    )
}

#[cfg(test)]
mod tests {
    use wend_core::{
        diagnostics::Severity,
        frame::{Content, Look},
        input::Mode,
        syntax::Highlight,
        theme::CursorDrawnBy,
    };
    use wend_term::style::Modifiers;

    use super::*;

    #[test]
    fn every_built_in_theme_draws_the_cursor_differently_in_each_mode() {
        for name in built_in_names() {
            // The rules only draw anything in a theme that has wend draw the cursor
            let theme = Theme {
                cursor_drawn_by: CursorDrawnBy::Wend,
                ..built_in(name).unwrap()
            };
            let cursor = |mode| {
                theme.resolve(Look {
                    cursor: Some(mode),
                    ..Look::default()
                })
            };

            assert_ne!(cursor(Mode::Normal), cursor(Mode::Insert), "{name}: insert");
            assert_ne!(cursor(Mode::Normal), cursor(Mode::Select), "{name}: select");
            assert_ne!(
                cursor(Mode::Select),
                cursor(Mode::Insert),
                "{name}: select and insert"
            );
        }
    }

    #[test]
    fn every_built_in_theme_draws_the_status_bar_apart_from_the_text_and_its_modes() {
        for name in built_in_names() {
            let theme = built_in(name).unwrap();
            let drawn = |content| {
                theme.resolve(Look {
                    content,
                    ..Look::default()
                })
            };
            let block = |content| drawn(content).background;
            let row = drawn(Content::Status).background;

            assert_ne!(row, drawn(Content::Plain).background, "{name}: the text");
            let normal = block(Content::StatusNormal);
            let select = block(Content::StatusSelect);
            let insert = block(Content::StatusInsert);
            assert_ne!(normal, row, "{name}: normal");
            assert_ne!(normal, insert, "{name}: insert");
            assert_ne!(normal, select, "{name}: select");
            assert_ne!(select, insert, "{name}: both");
        }
    }

    #[test]
    fn every_built_in_theme_draws_an_info_message_apart_from_plain_text_and_an_error() {
        for name in built_in_names() {
            let theme = built_in(name).unwrap();
            let drawn = |content| {
                theme.resolve(Look {
                    content,
                    ..Look::default()
                })
            };

            assert_ne!(drawn(Content::Info), drawn(Content::Plain), "{name}: plain");
            assert_ne!(drawn(Content::Info), drawn(Content::Error), "{name}: error");
        }
    }

    #[test]
    fn every_built_in_theme_draws_a_warning_apart_from_the_other_messages() {
        for name in built_in_names() {
            let theme = built_in(name).unwrap();
            let drawn = |content| {
                theme.resolve(Look {
                    content,
                    ..Look::default()
                })
            };

            assert_ne!(
                drawn(Content::Warning),
                drawn(Content::Plain),
                "{name}: plain"
            );
            assert_ne!(
                drawn(Content::Warning),
                drawn(Content::Error),
                "{name}: error"
            );
            assert_ne!(
                drawn(Content::Warning),
                drawn(Content::Info),
                "{name}: info"
            );
        }
    }

    #[test]
    fn every_built_in_theme_draws_each_severity_as_its_own_underline() {
        let severities = [
            Severity::Error,
            Severity::Warning,
            Severity::Information,
            Severity::Hint,
        ];
        for name in built_in_names() {
            let theme = built_in(name).unwrap();
            let drawn = severities.map(|severity| {
                theme.resolve(Look {
                    diagnostic: Some(severity),
                    ..Look::default()
                })
            });

            for (index, style) in drawn.iter().enumerate() {
                assert!(style.underline.is_some(), "{name}: {index} has no line");
                assert!(
                    !drawn[..index].contains(style),
                    "{name}: {index} is not its own"
                );
            }
        }
    }

    #[test]
    fn every_built_in_theme_draws_the_markup_kinds_apart_from_plain_text() {
        let kinds = [
            Highlight::Emphasis,
            Highlight::Heading,
            Highlight::Link,
            Highlight::Raw,
            Highlight::Strong,
        ];
        for name in built_in_names() {
            let theme = built_in(name).unwrap();
            let drawn = |content| {
                theme.resolve(Look {
                    content,
                    ..Look::default()
                })
            };

            for kind in kinds {
                assert_ne!(
                    drawn(Content::Text(kind)),
                    drawn(Content::Plain),
                    "{name}: {kind:?} looks like plain text"
                );
            }
            assert_ne!(
                drawn(Content::Text(Highlight::Emphasis)),
                drawn(Content::Text(Highlight::Strong)),
                "{name}: emphasis and strong look the same"
            );
        }
    }

    #[test]
    fn every_built_in_theme_parses_and_is_named_once() {
        for &(name, text) in BUILT_IN {
            assert!(text.parse::<Theme>().is_ok(), "{name} parses");
            let count = BUILT_IN.iter().filter(|(known, _)| *known == name).count();
            assert_eq!(count, 1, "{name} is listed once");
        }
    }

    /// The comment lines from the explanation every theme file starts with, down to the
    /// last one.
    fn explanation(text: &str) -> Vec<&str> {
        text.lines()
            .skip_while(|line| *line != "# A wend theme. Save it as `<name>.toml` in the `themes` folder next to config.toml, and pick")
            .filter(|line| line.starts_with('#'))
            .collect()
    }

    #[test]
    fn every_built_in_theme_explains_itself_the_same_way() {
        let first = explanation(built_in_text("default").unwrap());

        assert!(first.len() > 20, "the first theme has the explanation");
        for &(name, text) in BUILT_IN {
            assert_eq!(explanation(text), first, "{name} explains differently");
        }
    }

    #[test]
    fn every_rule_of_a_built_in_theme_has_a_comment() {
        for &(name, text) in BUILT_IN {
            let lines: Vec<_> = text.lines().collect();
            let rules: Vec<_> = (0..lines.len())
                .filter(|&row| lines[row].starts_with('['))
                .collect();
            assert_eq!(rules.len(), 50, "{name} has a section for every rule");
            for row in rules {
                assert!(
                    lines[row - 1].starts_with("# "),
                    "{name}: {} has no comment above it",
                    lines[row]
                );
            }
        }
    }

    #[test]
    fn every_built_in_theme_lists_every_modifier() {
        for &(name, text) in BUILT_IN {
            for (modifier, ..) in Modifiers::ALL {
                assert!(
                    text.contains(&format!("#   \"{modifier}\"")),
                    "{name} doesn't list {modifier}"
                );
            }
        }
    }

    #[test]
    fn a_theme_file_must_say_every_rule() {
        assert!(
            "[keyword]\nforeground = \"#ff0000\"\n"
                .parse::<Theme>()
                .is_err(),
            "the other rules are missing"
        );
    }

    /// The first built-in theme with its keyword section swapped for `rule`.
    fn with_keyword(rule: &str) -> String {
        let text = built_in_text("default").unwrap();
        let (before, rest) = text.split_once("[keyword]\n").unwrap();
        let (_, after) = rest.split_once("\n\n").unwrap();
        format!("{before}[keyword]\n{rule}\n\n{after}")
    }

    #[test]
    fn bad_theme_files_are_errors() {
        assert!(
            with_keyword("foreground = \"#ff0000\"\nmodifiers = [\"bold\"]")
                .parse::<Theme>()
                .is_ok(),
            "a color and a modifier are what a rule is made of"
        );
        assert!(
            with_keyword("foreground = \"red\"")
                .parse::<Theme>()
                .is_err(),
            "a color is hex, not a name"
        );
        assert!(
            with_keyword("foreground = \"#ff00\"")
                .parse::<Theme>()
                .is_err(),
            "a color is six digits"
        );
        assert!(
            with_keyword("foreground = \"#+1+2+3\"")
                .parse::<Theme>()
                .is_err(),
            "a color is hex digits, not anything from_str_radix takes"
        );
        assert!(
            with_keyword("modifiers = [\"loud\"]")
                .parse::<Theme>()
                .is_err(),
            "no such modifier"
        );
        assert!(
            format!("{}\n[keywrd]\n", built_in_text("default").unwrap())
                .parse::<Theme>()
                .is_err(),
            "a typo is not ignored"
        );
    }
}
