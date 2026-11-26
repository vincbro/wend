use std::{collections::BTreeMap, path::Path};

use serde::Deserialize;

use super::{Error, Result};
use crate::syntax::LanguageTag;

/// What the config says about one language that the core reads: the endings of its files.
/// Everything else the table holds, such as the grammar and the settings, is the frontend's to
/// read, since it may be a command that only the frontend runs.
#[derive(Debug, Deserialize)]
struct Entry {
    #[serde(default)]
    endings: Vec<Box<str>>,
}

/// Which language each file belongs to, from the endings the config gives the languages.
///
/// An ending that starts with a dot is the end of a file name (`.rs`, `.d.ts`), and one without a
/// dot is a whole file name (`Makefile`). Of the endings a file name has, the longest decides.
/// A language is any name, so `rust_v2` is as good as `rust`.
///
/// After every public call no ending belongs to two languages, which `try_from` refuses, and
/// `endings` holds the longest first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "BTreeMap<Box<str>, Entry>")]
pub struct Languages {
    endings: Box<[(Box<str>, LanguageTag)]>,
}

impl Languages {
    /// Returns the language the file at `path` belongs to, none for one that no ending names.
    #[must_use]
    pub fn detect(&self, path: &Path) -> Option<&LanguageTag> {
        let name = path.file_name()?.to_str()?;
        self.endings
            .iter()
            .find(|(ending, _)| {
                if ending.starts_with('.') {
                    name.ends_with(&**ending)
                } else {
                    name == &**ending
                }
            })
            .map(|(_, tag)| tag)
    }
}

impl TryFrom<BTreeMap<Box<str>, Entry>> for Languages {
    type Error = Error;

    fn try_from(languages: BTreeMap<Box<str>, Entry>) -> Result<Self> {
        let mut endings: Vec<(Box<str>, LanguageTag)> = vec![];
        for (name, entry) in &languages {
            for ending in &entry.endings {
                claim(&mut endings, name, ending)?;
            }
        }
        endings.sort_by(|(left, _), (right, _)| {
            right.len().cmp(&left.len()).then_with(|| left.cmp(right))
        });
        Ok(Self {
            endings: endings.into(),
        })
    }
}

/// Gives `ending` to the language `name`, unless another language has it already. The same
/// language naming an ending twice is no conflict.
fn claim(endings: &mut Vec<(Box<str>, LanguageTag)>, name: &str, ending: &str) -> Result<()> {
    if ending.is_empty() || ending == "." {
        return Err(Error::EmptyEnding(name.into()));
    }
    match endings.iter().find(|(known, _)| &**known == ending) {
        Some((_, first)) if first.as_str() != name => Err(Error::EndingClaimed {
            ending: ending.into(),
            first: first.as_str().into(),
            second: name.into(),
        }),
        Some(_) => Ok(()),
        None => {
            endings.push((ending.into(), LanguageTag::new(name)));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn detected(config: &Config, path: &str) -> Option<String> {
        config
            .languages
            .detect(Path::new(path))
            .map(|tag| tag.as_str().to_owned())
    }

    #[test]
    fn rust_files_are_rust_by_default() {
        let config = Config::default();

        assert_eq!(detected(&config, "src/main.rs").as_deref(), Some("rust"));
        assert_eq!(detected(&config, "notes.txt"), None, "no ending names it");
    }

    #[test]
    fn a_language_is_any_name_and_a_new_one_takes_endings_nobody_has() {
        let config = Config::parse("[languages.my_lang]\nendings = [\".ml2\"]\n").unwrap();

        assert_eq!(detected(&config, "a/b.ml2").as_deref(), Some("my_lang"));
        assert_eq!(
            detected(&config, "a.rs").as_deref(),
            Some("rust"),
            "rust is still there"
        );
    }

    #[test]
    fn an_ending_two_languages_claim_is_an_error_naming_both() {
        let error = Config::parse("[languages.rust_v2]\nendings = [\".rs\"]\n").unwrap_err();

        let text = format!("{error:?}");
        assert!(
            text.contains(".rs") && text.contains("rust") && text.contains("rust_v2"),
            "{text}"
        );
    }

    #[test]
    fn taking_an_ending_from_a_built_in_language_means_changing_that_language() {
        let config = Config::parse(
            "[languages.rust]\nendings = []\n[languages.rust_v2]\nendings = [\".rs\"]\n",
        )
        .unwrap();

        assert_eq!(detected(&config, "a.rs").as_deref(), Some("rust_v2"));
    }

    #[test]
    fn a_setting_the_core_doesnt_read_is_left_for_the_frontend() {
        let config = Config::parse("[languages.rust]\nmax_width = \"a command\"\n").unwrap();

        assert_eq!(
            detected(&config, "a.rs").as_deref(),
            Some("rust"),
            "the endings stay when another field is set"
        );
    }

    #[test]
    fn a_language_can_inherit_another_and_change_its_endings() {
        let config =
            Config::parse("[languages.rust_v2]\ninherits = \"rust\"\nendings = [\".rs2\"]\n")
                .unwrap();

        assert_eq!(detected(&config, "a.rs2").as_deref(), Some("rust_v2"));
        assert_eq!(
            detected(&config, "a.rs").as_deref(),
            Some("rust"),
            "rust keeps its own"
        );
    }

    #[test]
    fn a_language_that_inherits_and_keeps_the_endings_of_its_parent_is_a_conflict() {
        assert!(Config::parse("[languages.rust_v2]\ninherits = \"rust\"\n").is_err());
    }

    #[test]
    fn a_template_is_not_a_language() {
        let config = Config::parse("[languages._mine]\nendings = [\".mine\"]\n").unwrap();

        assert_eq!(
            detected(&config, "a.mine"),
            None,
            "templates own no endings"
        );
    }

    #[test]
    fn the_longest_ending_decides() {
        let config = Config::parse(
            "[languages.typescript]\nendings = [\".ts\"]\n[languages.declarations]\nendings = [\".d.ts\"]\n",
        )
        .unwrap();

        assert_eq!(detected(&config, "a.ts").as_deref(), Some("typescript"));
        assert_eq!(detected(&config, "a.d.ts").as_deref(), Some("declarations"));
    }

    #[test]
    fn an_ending_without_a_dot_is_a_whole_file_name() {
        let config = Config::parse("[languages.make]\nendings = [\"Makefile\"]\n").unwrap();

        assert_eq!(detected(&config, "src/Makefile").as_deref(), Some("make"));
        assert_eq!(detected(&config, "GNUMakefile"), None, "it is not a suffix");
    }

    #[test]
    fn an_empty_ending_is_an_error() {
        assert!(Config::parse("[languages.x]\nendings = [\"\"]\n").is_err());
        assert!(Config::parse("[languages.x]\nendings = [\".\"]\n").is_err());
    }

    #[test]
    fn a_language_naming_an_ending_twice_is_no_conflict() {
        assert!(Config::parse("[languages.x]\nendings = [\".x\", \".x\"]\n").is_ok());
    }
}
