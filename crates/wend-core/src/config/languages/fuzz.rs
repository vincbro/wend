//! Builds languages with random endings and names, and checks what the config makes of them
//! against a plain model that looks at every pair (S-INVARIANTS).

use std::{collections::BTreeSet, fmt::Write as _};

use proptest::{collection, prelude::*};

use crate::config::Config;

/// A language as the generator makes it. The tags and names are all in a corner of the alphabet
/// the default languages don't use, and differ only in case, are empty or repeat one another, so
/// that every rule is met by some table.
#[derive(Debug, Clone)]
struct Language {
    tag: &'static str,
    endings: Vec<&'static str>,
    names: Vec<&'static str>,
}

const TAGS: [&str; 4] = ["xa", "XA", "xb", "xc"];
const ENDINGS: [&str; 4] = [".qa", ".qb", "Qfile", ""];
const NAMES: [&str; 8] = ["qn", "QN", "qm", "xa", "XA", "xb", "", "qo"];

fn language() -> impl Strategy<Value = Language> {
    (
        prop::sample::select(TAGS.to_vec()),
        collection::vec(prop::sample::select(ENDINGS.to_vec()), 0..3),
        collection::vec(prop::sample::select(NAMES.to_vec()), 0..4),
    )
        .prop_map(|(tag, endings, names)| Language {
            tag,
            endings,
            names,
        })
}

/// The table of a language per tag, a tag naming one table, as TOML does.
fn text(languages: &[Language]) -> String {
    let mut seen = BTreeSet::new();
    let mut text = String::new();
    for language in languages
        .iter()
        .filter(|language| seen.insert(language.tag))
    {
        let list = |items: &[&str]| {
            items
                .iter()
                .map(|item| format!("\"{item}\""))
                .collect::<Vec<_>>()
                .join(", ")
        };
        writeln!(
            text,
            "[languages.{}]\nendings = [{}]\nnames = [{}]",
            language.tag,
            list(&language.endings),
            list(&language.names)
        )
        .expect("writing to a String works");
    }
    text
}

/// What the rules say, written the long way: whether the languages are allowed, and for a name
/// the language the config has to find for it.
struct Model {
    languages: Vec<Language>,
}

impl Model {
    fn new(languages: &[Language]) -> Self {
        let mut seen = BTreeSet::new();
        Self {
            languages: languages
                .iter()
                .filter(|language| seen.insert(language.tag))
                .cloned()
                .collect(),
        }
    }

    fn is_allowed(&self) -> bool {
        let claims = |pick: fn(&Language) -> &[&'static str]| {
            let mut all = vec![];
            for language in &self.languages {
                let mut mine: Vec<&str> = pick(language).to_vec();
                mine.sort_unstable();
                mine.dedup();
                all.extend(mine.into_iter().map(|item| (item, language.tag)));
            }
            all
        };
        let endings = claims(|language| &language.endings);
        let names = claims(|language| &language.names);
        let no_empty = self
            .languages
            .iter()
            .all(|language| !language.endings.contains(&"") && !language.names.contains(&""));
        let endings_alone = endings.iter().all(|(ending, tag)| {
            endings
                .iter()
                .all(|(other, other_tag)| ending != other || tag == other_tag)
        });
        let names_alone = names.iter().all(|(name, tag)| {
            names
                .iter()
                .all(|(other, other_tag)| !name.eq_ignore_ascii_case(other) || tag == other_tag)
        });
        let names_are_no_other_tag = names.iter().all(|(name, tag)| {
            self.languages
                .iter()
                .all(|other| other.tag == *tag || !other.tag.eq_ignore_ascii_case(name))
        });
        no_empty && endings_alone && names_alone && names_are_no_other_tag
    }

    /// The language a name is: a tag of its own spelling, else a name of its own spelling, else
    /// a tag or a name in any case.
    fn find(&self, name: &str) -> Option<&'static str> {
        let tag = |same: fn(&str, &str) -> bool| {
            self.languages
                .iter()
                .find(|language| same(language.tag, name))
                .map(|language| language.tag)
        };
        let named = |same: fn(&str, &str) -> bool| {
            self.languages
                .iter()
                .find(|language| language.names.iter().any(|known| same(known, name)))
                .map(|language| language.tag)
        };
        let exact: fn(&str, &str) -> bool = |left, right| left == right;
        let any_case: fn(&str, &str) -> bool = str::eq_ignore_ascii_case;
        tag(exact)
            .or_else(|| named(exact))
            .or_else(|| tag(any_case))
            .or_else(|| named(any_case))
    }
}

proptest! {
    #[test]
    fn the_config_allows_the_languages_the_model_does_and_finds_what_it_finds(
        languages in collection::vec(language(), 0..5),
    ) {
        let model = Model::new(&languages);

        let parsed = Config::parse(&text(&languages));

        prop_assert_eq!(
            parsed.is_ok(),
            model.is_allowed(),
            "{:?} is allowed when no ending or name is claimed twice or empty, and no name is \
             another language's tag, got {:?}",
            languages,
            parsed.as_ref().err()
        );
        if let Ok(config) = parsed {
            for name in NAMES.iter().chain(&TAGS).chain(&["QA", "XB", "nothing"]) {
                prop_assert_eq!(
                    config
                        .languages
                        .by_name(name)
                        .map(|tag| tag.as_str().to_owned()),
                    model.find(name).map(str::to_owned),
                    "what {} is called, with {:?}",
                    name,
                    languages
                );
            }
        }
    }
}
