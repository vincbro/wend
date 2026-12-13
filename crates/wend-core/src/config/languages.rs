use std::{collections::BTreeMap, path::Path};

use serde::Deserialize;

use super::{Error, Result};
use crate::syntax::LanguageTag;

#[cfg(test)]
mod fuzz;

/// What the config says about one language that the core reads: the endings of its files and
/// the names it goes by. Everything else the table holds, such as the grammar and the settings,
/// is the frontend's to read, since it may be a command that only the frontend runs.
#[derive(Debug, Deserialize)]
struct Entry {
    #[serde(default)]
    endings: Box<[Box<str>]>,
    /// What text that names a language, such as a fence in Markdown, may call this one besides its
    /// tag.
    #[serde(default)]
    names: Box<[Box<str>]>,
    /// The names of the servers it is shown with, of which the frontend runs the first.
    #[serde(default)]
    servers: Box<[Box<str>]>,
}

/// Which language each file belongs to, from the endings the config gives the languages.
///
/// An ending that starts with a dot is the end of a file name (`.rs`, `.d.ts`), and one without a
/// dot is a whole file name (`Makefile`). Of the endings a file name has, the longest decides.
/// A language is any name, so `rust_v2` is as good as `rust`.
///
/// A language is also what text calls it: its tag, or one of its names. After every public call
/// no ending and no name belongs to two languages, no name is another language's tag, and no
/// ending or name is empty, which `try_from` refuses, and `endings` holds the longest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "BTreeMap<Box<str>, Entry>")]
pub struct Languages {
    endings: Box<[(Box<str>, LanguageTag)]>,
    /// The tag of every language, so that a name that is one needs no listing.
    tags: Box<[LanguageTag]>,
    names: Box<[(Box<str>, LanguageTag)]>,
    /// The server of every language that has one.
    servers: Box<[(LanguageTag, Box<str>)]>,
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

impl Languages {
    /// The name of the server that is run for `tag`, none when it lists none.
    #[must_use]
    pub fn server_of(&self, tag: &LanguageTag) -> Option<&str> {
        self.servers
            .iter()
            .find(|(language, _)| language == tag)
            .map(|(_, server)| &**server)
    }

    /// Returns the language that text calls `name`: the one with that tag, or else the one that
    /// lists it as a name, each spelled as it is and then in any ASCII case. None for a name that
    /// no language has.
    #[must_use]
    pub fn by_name(&self, name: &str) -> Option<&LanguageTag> {
        let tag =
            |same: fn(&str, &str) -> bool| self.tags.iter().find(|tag| same(tag.as_str(), name));
        let named = |same: fn(&str, &str) -> bool| {
            self.names
                .iter()
                .find(|(known, _)| same(known, name))
                .map(|(_, tag)| tag)
        };
        let exact: fn(&str, &str) -> bool = |left, right| left == right;
        let any_case: fn(&str, &str) -> bool = str::eq_ignore_ascii_case;
        tag(exact)
            .or_else(|| named(exact))
            .or_else(|| tag(any_case))
            .or_else(|| named(any_case))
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
        let mut names: Vec<(Box<str>, LanguageTag)> = vec![];
        for (language, entry) in &languages {
            for name in &entry.names {
                claim_name(&mut names, &languages, language, name)?;
            }
        }
        let mut servers = Vec::new();
        for (language, entry) in &languages {
            if entry.servers.iter().any(|server| server.is_empty()) {
                return Err(Error::EmptyLanguageServer(language.clone()));
            }
            if let Some(server) = entry.servers.first() {
                servers.push((LanguageTag::new(language), server.clone()));
            }
        }
        Ok(Self {
            servers: servers.into(),
            endings: endings.into(),
            tags: languages.keys().map(|tag| LanguageTag::new(tag)).collect(),
            names: names.into(),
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

/// Gives `name` to the language `language`, unless another language has it already or it is the
/// tag of another. The same language naming it twice, or by its own tag, is no conflict.
fn claim_name(
    names: &mut Vec<(Box<str>, LanguageTag)>,
    languages: &BTreeMap<Box<str>, Entry>,
    language: &str,
    name: &str,
) -> Result<()> {
    if name.is_empty() {
        return Err(Error::EmptyName(language.into()));
    }
    let others = languages
        .keys()
        .find(|tag| &***tag != language && tag.eq_ignore_ascii_case(name));
    if let Some(tag) = others {
        return Err(Error::NameIsATag {
            name: name.into(),
            language: language.into(),
            tag: tag.clone(),
        });
    }
    // Its own tag, in any case, is already what it is called
    if language.eq_ignore_ascii_case(name) {
        return Ok(());
    }
    match names
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
    {
        Some((_, first)) if first.as_str() != language => Err(Error::NameClaimed {
            name: name.into(),
            first: first.as_str().into(),
            second: language.into(),
        }),
        Some(_) => Ok(()),
        None => {
            names.push((name.into(), LanguageTag::new(language)));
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
        let config = Config::parse(
            "[languages.rust_v2]\ninherits = \"rust\"\nendings = [\".rs2\"]\nnames = []\n",
        )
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

    fn named(config: &Config, name: &str) -> Option<String> {
        config
            .languages
            .by_name(name)
            .map(|tag| tag.as_str().to_owned())
    }

    #[test]
    fn a_language_is_found_by_its_tag_and_by_its_names() {
        let config = Config::default();

        assert_eq!(named(&config, "rust").as_deref(), Some("rust"), "its tag");
        assert_eq!(named(&config, "rs").as_deref(), Some("rust"), "its name");
        assert_eq!(named(&config, "js").as_deref(), Some("javascript"));
        assert_eq!(named(&config, "klingon"), None, "no language has it");
    }

    #[test]
    fn a_name_is_found_whatever_its_case() {
        let config = Config::default();

        assert_eq!(named(&config, "JavaScript").as_deref(), Some("javascript"));
        assert_eq!(named(&config, "JS").as_deref(), Some("javascript"));
        assert_eq!(named(&config, "RUST").as_deref(), Some("rust"));
    }

    #[test]
    fn a_name_of_a_new_language_is_found() {
        let config = Config::parse("[languages.my_lang]\nnames = [\"ml2\"]\n").unwrap();

        assert_eq!(named(&config, "ml2").as_deref(), Some("my_lang"));
        assert_eq!(
            named(&config, "rs").as_deref(),
            Some("rust"),
            "the rest stays"
        );
    }

    #[test]
    fn a_name_two_languages_claim_is_an_error_naming_both() {
        let error = Config::parse("[languages.mine]\nnames = [\"rs\"]\n").unwrap_err();

        let text = format!("{error:?}");
        assert!(
            text.contains("rs") && text.contains("rust") && text.contains("mine"),
            "{text}"
        );
    }

    #[test]
    fn a_name_that_is_the_tag_of_another_language_is_an_error() {
        let error = Config::parse("[languages.mine]\nnames = [\"Rust\"]\n").unwrap_err();

        let text = format!("{error:?}");
        assert!(
            text.contains("`Rust`") && text.contains("`mine`") && text.contains("`rust`"),
            "a lookup would not know which it means: {text}"
        );
    }

    #[test]
    fn a_language_may_list_its_own_tag_and_a_name_twice() {
        assert!(Config::parse("[languages.rust]\nnames = [\"rust\", \"rs\", \"rs\"]\n").is_ok());
    }

    #[test]
    fn an_empty_name_is_an_error() {
        assert!(Config::parse("[languages.x]\nnames = [\"\"]\n").is_err());
    }

    #[test]
    fn a_language_that_inherits_and_keeps_the_names_of_its_parent_is_a_conflict() {
        let error =
            Config::parse("[languages.rust_v2]\ninherits = \"rust\"\nendings = [\".rs2\"]\n")
                .unwrap_err();

        let text = format!("{error:?}");
        assert!(
            text.contains("`rs`") && text.contains("`rust_v2`"),
            "its parent's names are its own too: {text}"
        );
    }

    #[test]
    fn a_name_spelled_as_a_tag_finds_that_tag_before_one_of_another_case() {
        let config = Config::parse("[languages.xa]\n[languages.XA]\nnames = [\"xq\"]\n").unwrap();

        assert_eq!(
            named(&config, "xa").as_deref(),
            Some("xa"),
            "its own spelling"
        );
        assert_eq!(named(&config, "XA").as_deref(), Some("XA"), "and the other");
        assert_eq!(
            named(&config, "xA").as_deref(),
            Some("XA"),
            "else the first in any case"
        );
    }

    #[test]
    fn a_name_that_is_the_tag_of_a_third_language_in_another_case_is_an_error() {
        let error =
            Config::parse("[languages.xa]\n[languages.XA]\n[languages.xb]\nnames = [\"xA\"]\n");

        assert!(
            error.is_err(),
            "xA is the tag of xa and of XA in another case, whichever is looked at first"
        );
    }

    #[test]
    fn a_language_with_an_empty_server_name_is_rejected() {
        assert!(
            Config::parse("[languages.xa]\nservers = [\"\"]\n").is_err(),
            "a server name cannot be empty"
        );
    }
}
