//! Answers the editor's questions about a language: which grammar it is written with and how
//! wide its text and its tabs are. The editor asks the first time it shows a file of the language,
//! so nothing is worked out for the languages a session never opens.
//!
//! A setting in the config is the value, or `{ command = "…" }` that prints it, which `resolve`
//! runs with the file the editor asked about in `WEND_FILE`, so
//! `rustfmt --print-config current "$WEND_FILE"` finds the `rustfmt.toml` of that file.

use std::{
    collections::BTreeMap,
    fs,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    str::FromStr,
    sync::{Arc, mpsc},
    thread,
};

use anyhow::Context;
use serde::{Deserialize, de::IntoDeserializer};
use wend_core::{
    config::{self, Grammar, Grammars, LanguageSettings, Mode, Resolvable},
    input::{Failure, GrammarFiles, Input},
    syntax::LanguageTag,
};

use crate::resolve::resolve;

/// What a `[languages.<tag>]` table says that the core doesn't read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    /// The endings of its files, which the core reads.
    #[serde(default)]
    endings: Vec<Box<str>>,
    /// The grammar it is highlighted with, the language's own name when there is none.
    grammar: Option<Resolvable<String>>,
    max_width: Option<Resolvable<u64>>,
    tab_width: Option<Resolvable<u64>>,
}

/// The `[languages]` tables of a config and the grammars they name, to answer for the languages
/// in it.
#[derive(Debug, Clone)]
pub(crate) struct Languages {
    entries: Arc<BTreeMap<String, Entry>>,
    grammars: Arc<Grammars>,
    /// Where `wend grammar build` puts the grammars it builds, none without a home folder.
    cache: Option<PathBuf>,
}

impl Languages {
    /// Reads the `[languages]` tables of the config file `text`, over the default ones, for a
    /// config that names `grammars`. A table with a setting the frontend doesn't know is an
    /// error, so a typo is said and not ignored.
    pub(crate) fn new(
        text: &str,
        grammars: Grammars,
        cache: Option<PathBuf>,
    ) -> anyhow::Result<Self> {
        let document = config::merged(text)?;
        let entries = match document.get("languages") {
            None => BTreeMap::new(),
            Some(table) => {
                let value = table
                    .clone()
                    .into_value()
                    .map_err(|_| anyhow::anyhow!("`languages` is not a table"))?;
                BTreeMap::deserialize(value.into_deserializer())
                    .context("a `[languages.<name>]` table is wrong")?
            }
        };
        Ok(Self {
            entries: Arc::new(entries),
            grammars: Arc::new(grammars),
            cache,
        })
    }

    /// The grammar each language uses, as the tool that builds them needs to know it: the name
    /// it resolves to, or why that can't be worked out. A command runs with no file.
    pub(crate) fn grammar_names(&self) -> Vec<(String, Result<String, String>)> {
        self.entries
            .iter()
            .map(|(tag, entry)| {
                let name = match &entry.grammar {
                    Some(setting) => resolve(setting, None),
                    None => Ok(tag.clone()),
                };
                (tag.clone(), name)
            })
            .collect()
    }

    /// Works out what the language `tag` says, for the file `path` that it is asked about, and
    /// sends it to the editor as input. It runs on a thread of its own, since a command takes a
    /// while.
    pub(crate) fn ask(&self, tag: LanguageTag, path: &Path, input: &mpsc::Sender<Input>) {
        let languages = self.clone();
        let path = path.to_owned();
        let input = input.clone();
        thread::spawn(move || languages.answer(&tag, &path, &input));
    }

    /// Sends the answer for `tag`, then the warnings about what it couldn't work out. The editor
    /// is gone when a send fails, and nobody is left to hear it.
    fn answer(&self, tag: &LanguageTag, path: &Path, input: &mpsc::Sender<Input>) {
        let entry = self.entries.get(tag.as_str());
        let mut warnings = vec![];
        let named = setting(
            entry.and_then(|entry| entry.grammar.as_ref()),
            path,
            "grammar",
            &mut warnings,
        );
        let grammar =
            entry.and_then(|_| self.grammar_of(tag, named.as_deref(), path, &mut warnings));
        let settings = LanguageSettings {
            max_width: setting(
                entry.and_then(|entry| entry.max_width.as_ref()),
                path,
                "max_width",
                &mut warnings,
            )
            .and_then(|number| u16::try_from(number).ok().filter(|width| *width > 0)),
            tab_width: setting(
                entry.and_then(|entry| entry.tab_width.as_ref()),
                path,
                "tab_width",
                &mut warnings,
            )
            .and_then(|number| usize::try_from(number).ok())
            .and_then(NonZeroUsize::new),
        };
        drop(input.send(Input::Language {
            tag: tag.clone(),
            grammar,
            settings,
        }));
        for reason in warnings {
            drop(input.send(Input::Failed(Failure::Settings {
                tag: tag.clone(),
                reason: reason.into(),
            })));
        }
    }

    /// The grammar the language `tag` is highlighted with. A language that names none and has no
    /// grammar of its own is plain text by choice. One that names a grammar the config doesn't
    /// have, or one that hasn't been built, is a warning.
    fn grammar_of(
        &self,
        tag: &LanguageTag,
        named: Option<&str>,
        path: &Path,
        warnings: &mut Vec<String>,
    ) -> Option<GrammarFiles> {
        let name = named.unwrap_or(tag.as_str());
        let loaded = self
            .grammars
            .get(name)
            .map(|grammar| self.load(name, grammar, path));
        match loaded {
            Some(Ok(files)) => Some(files),
            Some(Err(Unavailable::Broken(reason))) => {
                warnings.push(reason);
                None
            }
            Some(Err(Unavailable::NotBuilt)) => {
                warnings.push(format!(
                    "the `{name}` grammar isn't built, run `wend grammar build {name}`"
                ));
                None
            }
            None => {
                if named.is_some() {
                    warnings.push(format!("the config has no grammar called `{name}`"));
                }
                None
            }
        }
    }

    /// Reads the files of the grammar `name` that `wend grammar build` put in the cache. Which
    /// folder that is depends on the mode in use: a git grammar is at its commit, and one that
    /// is built from a folder or already built is under `local`.
    fn load(
        &self,
        name: &str,
        grammar: &Grammar,
        file: &Path,
    ) -> Result<GrammarFiles, Unavailable> {
        let broken = |field: &str, reason: String| {
            Unavailable::Broken(format!("the `{name}` grammar: {field}: {reason}"))
        };
        let table = |present: bool, mode: &str| {
            if present {
                Ok(())
            } else {
                Err(broken("use", format!("it has no `{mode}` table")))
            }
        };
        match resolve(&grammar.mode, Some(file)).map_err(|reason| broken("use", reason))? {
            Mode::Git => {
                table(grammar.git.is_some(), "git")?;
                let revision = grammar
                    .git
                    .as_ref()
                    .map(|git| resolve(&git.revision, Some(file)))
                    .transpose()
                    .map_err(|reason| broken("rev", reason))?
                    .unwrap_or_default();
                self.cached(name, &revision)
            }
            Mode::Source => {
                table(grammar.source.is_some(), "source")?;
                self.cached(name, "local")
            }
            Mode::Path => {
                table(grammar.path.is_some(), "path")?;
                self.cached(name, "local")
            }
        }
    }

    /// The files `wend grammar build` put in the cache for the grammar `name` at `revision`.
    fn cached(&self, name: &str, revision: &str) -> Result<GrammarFiles, Unavailable> {
        let directory = self
            .cache
            .as_ref()
            .ok_or(Unavailable::NotBuilt)?
            .join(name)
            .join(revision);
        let wasm_path = directory.join("grammar.wasm");
        if !wasm_path.exists() {
            return Err(Unavailable::NotBuilt);
        }
        Ok(GrammarFiles {
            wasm: read(&wasm_path)?,
            highlights: read(&directory.join("highlights.scm"))?,
        })
    }
}

/// Why a grammar can't be given to the editor.
#[derive(Debug)]
enum Unavailable {
    /// Nothing is in the cache for it yet.
    NotBuilt,
    /// There is something, and it can't be read.
    Broken(String),
}

/// Reads the file at `path`.
fn read(path: &Path) -> Result<Box<[u8]>, Unavailable> {
    fs::read(path)
        .map(Vec::into_boxed_slice)
        .map_err(|error| Unavailable::Broken(format!("cannot read {}: {error}", path.display())))
}

/// Returns the value of the setting `name` for the file `path`. A command that fails, takes too
/// long or prints what isn't a value is a warning, and the setting is left out.
fn setting<T: FromStr + Clone>(
    setting: Option<&Resolvable<T>>,
    path: &Path,
    name: &str,
    warnings: &mut Vec<String>,
) -> Option<T> {
    match resolve(setting?, Some(path)) {
        Ok(value) => Some(value),
        Err(reason) => {
            warnings.push(format!("{name}: {reason}, so the default is used"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, process};

    use wend_core::config::Config;

    use super::*;

    fn languages(text: &str, cache: Option<PathBuf>) -> Languages {
        let grammars = Config::parse(text).unwrap().grammars;
        Languages::new(text, grammars, cache).unwrap()
    }

    fn asked_with(languages: &Languages, tag: &str, path: &Path) -> Vec<Input> {
        let (sender, receiver) = mpsc::channel();
        languages.ask(LanguageTag::new(tag), path, &sender);
        drop(sender);
        receiver.iter().collect()
    }

    fn asked(config: &str, tag: &str, path: &Path) -> Vec<Input> {
        asked_with(&languages(config, None), tag, path)
    }

    /// An empty folder of the test's own, which is removed when it ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(test: &str) -> Self {
            let path = env::temp_dir().join(format!("wend-{test}-{}", process::id()));
            drop(fs::remove_dir_all(&path));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    fn files_of(inputs: &[Input]) -> &GrammarFiles {
        match &inputs[0] {
            Input::Language {
                grammar: Some(files),
                ..
            } => files,
            other => panic!("no grammar: {other:?}"),
        }
    }

    fn settings(inputs: &[Input]) -> LanguageSettings {
        match &inputs[0] {
            Input::Language { settings, .. } => *settings,
            other => panic!("not the language: {other:?}"),
        }
    }

    fn warnings(inputs: &[Input]) -> Vec<String> {
        inputs[1..]
            .iter()
            .map(|input| match input {
                Input::Failed(Failure::Settings { reason, .. }) => reason.to_string(),
                other => panic!("not a warning: {other:?}"),
            })
            .collect()
    }

    const PYTHON: &str = "[languages.python]\nendings = [\".py\"]\n\
         [grammars.python.git]\nurl = \"https://x/python\"\nrev = \"abc123\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";

    #[test]
    fn a_grammar_that_was_built_is_read_from_the_cache_at_its_commit() {
        let cache = Folder::new("cached");
        built(&cache.0, "python", "abc123", b"wasm");

        let inputs = asked_with(
            &languages(PYTHON, Some(cache.0.clone())),
            "python",
            Path::new("a.py"),
        );

        assert_eq!(&*files_of(&inputs).wasm, b"wasm");
        assert_eq!(&*files_of(&inputs).highlights, b"(query)");
        assert_eq!(inputs.len(), 1, "nothing to warn about");
    }

    #[test]
    fn a_grammar_built_for_another_commit_is_not_built_for_this_one() {
        let cache = Folder::new("old-commit");
        built(&cache.0, "python", "older", b"wasm");

        let inputs = asked_with(
            &languages(PYTHON, Some(cache.0.clone())),
            "python",
            Path::new("a.py"),
        );

        assert!(matches!(&inputs[0], Input::Language { grammar: None, .. }));
        assert_eq!(
            warnings(&inputs),
            ["the `python` grammar isn't built, run `wend grammar build python`"]
        );
    }

    /// Puts a grammar called `name` in `cache` under `folder`, so a language that names it finds
    /// it.
    fn built(cache: &Path, name: &str, folder: &str, wasm: &[u8]) {
        let directory = cache.join(name).join(folder);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("grammar.wasm"), wasm).unwrap();
        fs::write(directory.join("highlights.scm"), b"(query)").unwrap();
    }

    /// Puts the Rust grammar in `cache` at the commit the default config pins.
    fn built_rust(cache: &Path, wasm: &[u8]) {
        let Some(Resolvable::Fixed(revision)) = Config::default()
            .grammars
            .get("rust")
            .and_then(|grammar| grammar.git.as_ref())
            .map(|git| git.revision.clone())
        else {
            panic!("rust is a git grammar with a commit");
        };
        built(cache, "rust", &revision, wasm);
    }

    #[test]
    fn rust_is_a_grammar_like_any_other_and_waits_to_be_built() {
        let cache = Folder::new("rust");
        let before = asked_with(
            &languages("", Some(cache.0.clone())),
            "rust",
            Path::new("a.rs"),
        );
        assert!(matches!(&before[0], Input::Language { grammar: None, .. }));
        assert_eq!(
            warnings(&before),
            ["the `rust` grammar isn't built, run `wend grammar build rust`"]
        );

        built_rust(&cache.0, b"built");

        let after = asked_with(
            &languages("", Some(cache.0.clone())),
            "rust",
            Path::new("a.rs"),
        );
        assert_eq!(&*files_of(&after).wasm, b"built");
        assert_eq!(after.len(), 1, "no warning once it is");
    }

    #[test]
    fn a_grammar_built_from_a_folder_or_already_built_is_under_local() {
        let cache = Folder::new("local");
        built(&cache.0, "x", "local", b"mine");
        built(&cache.0, "y", "local", b"theirs");
        let config = "[languages.x]\nendings = [\".x\"]\n[grammars.x.source]\ndirectory = \"~/x\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n\
                      [languages.y]\nendings = [\".y\"]\n[grammars.y.path]\nwasm = \"y.wasm\"\nhighlights = \"y.scm\"\n";
        let languages = languages(config, Some(cache.0.clone()));

        let x = asked_with(&languages, "x", Path::new("a.x"));
        let y = asked_with(&languages, "y", Path::new("a.y"));

        assert_eq!(&*files_of(&x).wasm, b"mine");
        assert_eq!(&*files_of(&y).wasm, b"theirs");
    }

    #[test]
    fn the_mode_in_use_decides_the_folder_and_can_come_from_a_command() {
        let cache = Folder::new("mode");
        built(&cache.0, "x", "local", b"local");
        built(&cache.0, "x", "abc", b"git");
        let config = "[languages.x]\nendings = [\".x\"]\n\
                      [grammars.x]\nuse = { command = 'echo source' }\n\
                      [grammars.x.git]\nurl = \"u\"\nrev = \"abc\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n\
                      [grammars.x.source]\ndirectory = \"~/x\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";

        let inputs = asked_with(
            &languages(config, Some(cache.0.clone())),
            "x",
            Path::new("a.x"),
        );

        assert_eq!(
            &*files_of(&inputs).wasm,
            b"local",
            "the command chose source"
        );
    }

    #[test]
    fn a_mode_a_command_chose_that_the_grammar_has_no_table_for_is_a_warning() {
        let cache = Folder::new("no-table");
        let config = "[languages.x]\nendings = [\".x\"]\n\
                      [grammars.x]\nuse = { command = 'echo git' }\n\
                      [grammars.x.source]\ndirectory = \"~/x\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";

        let inputs = asked_with(
            &languages(config, Some(cache.0.clone())),
            "x",
            Path::new("a.x"),
        );

        assert!(
            warnings(&inputs)[0].contains("no `git` table"),
            "{inputs:?}"
        );
    }

    #[test]
    fn the_commit_of_a_git_grammar_can_come_from_a_command() {
        let cache = Folder::new("rev");
        built(&cache.0, "x", "from-command", b"git");
        let config = "[languages.x]\nendings = [\".x\"]\n\
                      [grammars.x.git]\nurl = \"u\"\nrev = { command = 'echo from-command' }\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";

        let inputs = asked_with(
            &languages(config, Some(cache.0.clone())),
            "x",
            Path::new("a.x"),
        );

        assert_eq!(&*files_of(&inputs).wasm, b"git");
    }

    #[test]
    fn a_number_is_the_setting_and_a_command_prints_it() {
        let inputs = asked(
            "[languages.x]\nendings = [\".x\"]\nmax_width = 80\ntab_width = { command = 'echo 2' }\n",
            "x",
            Path::new("a.x"),
        );

        assert_eq!(inputs.len(), 1, "nothing to warn about");
        assert_eq!(
            settings(&inputs),
            LanguageSettings {
                max_width: Some(80),
                tab_width: NonZeroUsize::new(2),
            }
        );
    }

    #[test]
    fn the_file_the_editor_asked_about_is_in_the_environment_and_not_in_the_command() {
        let inputs = asked(
            "[languages.x]\nmax_width = { command = 'basename \"$WEND_FILE\" | tr -dc 0-9' }\n",
            "x",
            Path::new("dir/file 42.x"),
        );

        assert_eq!(settings(&inputs).max_width, Some(42));
    }

    #[test]
    fn a_command_that_fails_is_a_warning_and_leaves_the_default() {
        let inputs = asked(
            "[languages.x]\nmax_width = { command = 'exit 3' }\ntab_width = { command = 'echo wide' }\n",
            "x",
            Path::new("a.x"),
        );

        assert_eq!(settings(&inputs), LanguageSettings::default());
        let reasons = warnings(&inputs);
        assert_eq!(reasons.len(), 2, "one for each setting: {reasons:?}");
        assert!(reasons[0].contains("max_width") && reasons[0].contains("exit status: 3"));
        assert!(reasons[1].contains("tab_width") && reasons[1].contains("not a valid value"));
    }

    #[test]
    fn a_language_that_inherits_has_the_settings_of_its_parent() {
        let inputs = asked(
            "[languages.mine]\ninherits = \"_prettier\"\nendings = [\".mine\"]\ntab_width = 7\n",
            "mine",
            Path::new("a.mine"),
        );

        assert_eq!(
            settings(&inputs),
            LanguageSettings {
                max_width: Some(80),
                tab_width: NonZeroUsize::new(7),
            },
            "80 from the template, and its own tab"
        );
    }

    #[test]
    fn a_language_with_no_grammar_of_its_own_is_plain_text_without_a_warning() {
        let inputs = asked("[languages.x]\nendings = [\".x\"]\n", "x", Path::new("a.x"));

        let Input::Language { grammar, .. } = &inputs[0] else {
            panic!("not the language: {inputs:?}");
        };
        assert!(grammar.is_none());
        assert_eq!(inputs.len(), 1, "no warning");
    }

    #[test]
    fn a_language_can_use_the_grammar_of_another() {
        let cache = Folder::new("shared");
        built_rust(&cache.0, b"rust");
        let languages = languages(
            "[languages.rust_v2]\nendings = [\".rs2\"]\ngrammar = \"rust\"\n",
            Some(cache.0.clone()),
        );

        let inputs = asked_with(&languages, "rust_v2", Path::new("a.rs2"));

        assert_eq!(
            &*files_of(&inputs).wasm,
            b"rust",
            "it has the Rust grammar under its own name"
        );
    }

    #[test]
    fn a_grammar_that_is_not_built_in_is_a_warning() {
        let inputs = asked(
            "[languages.x]\ngrammar = \"nothing\"\n",
            "x",
            Path::new("a.x"),
        );

        assert!(matches!(
            &inputs[1],
            Input::Failed(Failure::Settings { .. })
        ));
    }

    #[test]
    fn a_setting_the_frontend_does_not_know_is_an_error() {
        assert!(
            Languages::new(
                "[languages.x]\nmax_widht = 80\n",
                Config::default().grammars,
                None
            )
            .is_err()
        );
    }

    #[test]
    fn every_language_of_the_default_config_says_its_grammar_its_width_and_its_tab() {
        let languages = Languages::new("", Config::default().grammars, None).unwrap();

        assert!(
            languages.entries.len() >= 12,
            "the languages that ship are there"
        );
        for (tag, entry) in languages.entries.iter() {
            assert_eq!(
                entry.grammar,
                Some(Resolvable::Fixed(tag.clone())),
                "{tag} names its grammar"
            );
            assert!(entry.max_width.is_some(), "{tag} says its width");
            assert!(entry.tab_width.is_some(), "{tag} says its tab");
        }
    }

    #[test]
    fn every_language_of_the_default_config_has_a_grammar_in_it() {
        let grammars = Config::default().grammars;
        let languages = Languages::new("", grammars.clone(), None).unwrap();

        for (language, name) in languages.grammar_names() {
            let name = name.unwrap();
            assert!(
                grammars.get(&name).is_some(),
                "the language {language} uses the grammar {name}, which the default config lacks"
            );
        }
    }

    #[test]
    fn the_default_config_has_a_table_that_parses() {
        assert!(Languages::new("", Config::default().grammars, None).is_ok());
    }

    #[test]
    fn rust_asks_rustfmt_what_it_would_format_a_file_with() {
        let directory = env::temp_dir().join(format!("wend-rustfmt-{}", process::id()));
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("rustfmt.toml"),
            "max_width = 77\ntab_spaces = 3\n",
        )
        .unwrap();
        let file = directory.join("a.rs");
        fs::write(&file, "fn a() {}\n").unwrap();

        let inputs = asked("", "rust", &file);
        fs::remove_dir_all(&directory).unwrap();

        assert_eq!(
            settings(&inputs),
            LanguageSettings {
                max_width: Some(77),
                tab_width: NonZeroUsize::new(3),
            },
            "{inputs:?}"
        );
    }
}
