//! Answers the editor's questions about a language: which grammar it is written with and how
//! wide its text and its tabs are. The editor asks the first time it shows a file of the language,
//! so nothing is worked out for the languages a session never opens.
//!
//! A setting in the config is the value, or `{ command = "…" }` that prints it, which `resolve`
//! runs with the file the editor asked about in `WEND_FILE`, so
//! `rustfmt --print-config current "$WEND_FILE"` finds the `rustfmt.toml` of that file.

use std::{
    collections::BTreeMap,
    fs, io, iter,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};

use anyhow::Context;
use serde::{Deserialize, de::IntoDeserializer};
use wend_core::{
    config::{self, Grammar, Grammars, LanguageSettings, Resolvable, Server, Servers},
    input::{Failure, GrammarFiles, Input, Message, OverlayFiles},
};
use wend_syntax::LanguageTag;

use crate::{
    config as cli_config, grammar,
    resolve::{self, Parse},
};

/// A grammar that parses parts of the text of a language, such as the inline parts of Markdown.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Overlay {
    /// The name of a grammar in `[grammars]`.
    grammar: Box<str>,
    /// The kinds of node of the language's own grammar that it parses, each as a text of its own
    /// and without its named children.
    on: Box<[Box<str>]>,
}

/// What a `[languages.<tag>]` table says that the core doesn't read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    /// The endings of its files, which the core reads.
    #[serde(default)]
    endings: Vec<Box<str>>,
    /// What text may call it besides its tag, which the core reads.
    #[serde(default)]
    names: Box<[Box<str>]>,
    /// The grammar it is highlighted with, the language's own name when there is none.
    grammar: Option<Resolvable<Box<str>>>,
    /// The grammars that parse parts of its text, which go over the colors of its own.
    #[serde(default)]
    overlays: Box<[Overlay]>,
    /// The language servers it is shown with, by the name of their `[servers]` table. Only the
    /// first is used for now.
    #[serde(default)]
    servers: Box<[Box<str>]>,
    max_width: Option<Resolvable<u64>>,
    tab_width: Option<Resolvable<u64>>,
}

/// The `[languages]` tables of a config and the grammars they name, to answer for the languages
/// in it.
#[derive(Debug, Clone)]
pub(crate) struct Languages {
    entries: Arc<BTreeMap<String, Entry>>,
    core: Arc<config::Languages>,
    grammars: Arc<Grammars>,
    servers: Arc<Servers>,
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
        let (entries, core) = match document.get("languages") {
            None => (BTreeMap::new(), config::Languages::default()),
            Some(table) => {
                let value = table
                    .clone()
                    .into_value()
                    .map_err(|_| anyhow::anyhow!("`languages` is not a table"))?;
                let entries = BTreeMap::deserialize(value.clone().into_deserializer())
                    .context("a `[languages.<name>]` table is wrong")?;
                let core = config::Languages::deserialize(value.into_deserializer())
                    .context("a `[languages.<name>]` table is wrong")?;
                (entries, core)
            }
        };
        check_overlays(&entries, &grammars)?;
        let servers = match document.get("servers") {
            None => Servers::default(),
            Some(table) => {
                let value = table
                    .clone()
                    .into_value()
                    .map_err(|_| anyhow::anyhow!("`servers` is not a table"))?;
                Servers::deserialize(value.into_deserializer())
                    .context("a `[servers.<name>]` table is wrong")?
            }
        };
        check_servers(&entries, &servers)?;
        Ok(Self {
            entries: Arc::new(entries),
            core: Arc::new(core),
            grammars: Arc::new(grammars),
            servers: Arc::new(servers),
            cache,
        })
    }

    /// The server the language `tag` is shown with and its name, which is the first it lists.
    pub(crate) fn server_of(&self, tag: &str) -> Option<(&str, &Server)> {
        let name = self.entries.get(tag)?.servers.first()?;
        Some((name, self.servers.get(name)?))
    }

    /// Whether `path` matches any configured language that lists a server.
    pub(crate) fn path_may_have_server(&self, path: &Path) -> bool {
        self.core
            .detect(path)
            .and_then(|tag| self.core.server_of(tag))
            .is_some()
    }

    /// The grammars each language uses, as the tool that builds them needs to know it: the name
    /// it resolves to, or why that can't be worked out, and then the grammars that overlay it. A
    /// command runs with no file.
    pub(crate) fn grammar_names(&self) -> Vec<(String, Result<String, String>)> {
        self.entries
            .iter()
            .flat_map(|(tag, entry)| {
                let name = match &entry.grammar {
                    Some(setting) => resolve::resolve(setting, None).map(String::from),
                    None => Ok(tag.clone()),
                };
                let overlays = entry
                    .overlays
                    .iter()
                    .map(|overlay| (tag.clone(), Ok(overlay.grammar.to_string())));
                iter::once((tag.clone(), name)).chain(overlays)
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

    /// Works out the grammar of the language `tag` alone, which text inside a file is written in,
    /// and sends it to the editor as input. It runs on a thread of its own, as `ask` does.
    pub(crate) fn ask_grammar(&self, tag: LanguageTag, input: &mpsc::Sender<Input>) {
        let languages = self.clone();
        let input = input.clone();
        thread::spawn(move || languages.answer_grammar(&tag, &input));
    }

    /// Sends the grammar of `tag`, then the warnings about what it couldn't work out. There is no
    /// file, so a command that names the grammar runs without one, and the widths are not asked.
    fn answer_grammar(&self, tag: &LanguageTag, input: &mpsc::Sender<Input>) {
        let entry = self.entries.get(tag.as_str());
        let mut warnings = vec![];
        let named = setting(
            entry.and_then(|entry| entry.grammar.as_ref()),
            None,
            "grammar",
            &mut warnings,
        );
        let grammar = entry
            .and_then(|_| self.grammar_of(tag, named.as_deref(), None, &mut warnings))
            .map(|mut files| {
                files.overlays = self.overlays_of(entry, None, &mut warnings);
                files
            });
        drop(input.send(Input::Grammar {
            tag: tag.clone(),
            grammar,
        }));
        for reason in warnings {
            drop(
                input.send(Input::Message(Message::Failed(Failure::Settings {
                    tag: tag.clone(),
                    reason: reason.into(),
                }))),
            );
        }
    }

    /// Sends the answer for `tag`, then the warnings about what it couldn't work out. The editor
    /// is gone when a send fails, and nobody is left to hear it.
    fn answer(&self, tag: &LanguageTag, path: &Path, input: &mpsc::Sender<Input>) {
        let entry = self.entries.get(tag.as_str());
        let mut warnings = vec![];
        let path = Some(path);
        let named = setting(
            entry.and_then(|entry| entry.grammar.as_ref()),
            path,
            "grammar",
            &mut warnings,
        );
        let grammar = entry
            .and_then(|_| self.grammar_of(tag, named.as_deref(), path, &mut warnings))
            .map(|mut files| {
                files.overlays = self.overlays_of(entry, path, &mut warnings);
                files
            });
        let max_width = setting(
            entry.and_then(|entry| entry.max_width.as_ref()),
            path,
            "max_width",
            &mut warnings,
        )
        .and_then(|number| match u16::try_from(number) {
            Ok(width) if width > 0 => Some(width),
            _ => {
                warnings.push(format!(
                    "max_width: `{number}` must be between 1 and {}",
                    u16::MAX
                ));
                None
            }
        });
        let tab_width = setting(
            entry.and_then(|entry| entry.tab_width.as_ref()),
            path,
            "tab_width",
            &mut warnings,
        )
        .and_then(|number| {
            if let Some(width) = usize::try_from(number).ok().and_then(NonZeroUsize::new) {
                Some(width)
            } else {
                warnings.push(format!("tab_width: `{number}` must be at least 1"));
                None
            }
        });
        let settings = LanguageSettings {
            max_width,
            tab_width,
        };
        drop(input.send(Input::Language {
            tag: tag.clone(),
            grammar,
            settings,
        }));
        for reason in warnings {
            drop(
                input.send(Input::Message(Message::Failed(Failure::Settings {
                    tag: tag.clone(),
                    reason: reason.into(),
                }))),
            );
        }
    }

    /// The grammar the language `tag` is highlighted with. A language that names none and has no
    /// grammar of its own is plain text by choice. One that names a grammar the config doesn't
    /// have, or one that hasn't been built, is a warning.
    fn grammar_of(
        &self,
        tag: &LanguageTag,
        named: Option<&str>,
        path: Option<&Path>,
        warnings: &mut Vec<String>,
    ) -> Option<GrammarFiles> {
        let name = named.unwrap_or(tag.as_str());
        let Some(grammar) = self.grammars.get(name) else {
            if named.is_some() {
                warnings.push(format!("the config has no grammar called `{name}`"));
            }
            return None;
        };
        self.files_of(name, grammar, path, warnings)
    }

    /// The files of the grammars that overlay the language of `entry`, leaving out one that
    /// can't be had and saying why.
    fn overlays_of(
        &self,
        entry: Option<&Entry>,
        path: Option<&Path>,
        warnings: &mut Vec<String>,
    ) -> Box<[OverlayFiles]> {
        let overlays = entry.map_or(&[][..], |entry| &entry.overlays);
        overlays
            .iter()
            .filter_map(|overlay| {
                let name = &overlay.grammar;
                // `new` checked that the config has it
                let grammar = self.grammars.get(name)?;
                let files = self.files_of(name, grammar, path, warnings)?;
                Some(OverlayFiles {
                    tag: LanguageTag::new(name),
                    wasm: files.wasm,
                    highlights: files.highlights,
                    on: overlay.on.clone(),
                })
            })
            .collect()
    }

    /// The files of the grammar `name`, which is in the config. One that hasn't been built, or
    /// can't be read, is a warning.
    fn files_of(
        &self,
        name: &str,
        grammar: &Grammar,
        path: Option<&Path>,
        warnings: &mut Vec<String>,
    ) -> Option<GrammarFiles> {
        match self.load(name, grammar, path) {
            Ok(files) => Some(files),
            Err(Unavailable::Broken(reason)) => {
                warnings.push(reason);
                None
            }
            Err(Unavailable::NotBuilt) => {
                warnings.push(format!(
                    "the `{name}` grammar isn't built, run `wend grammar build {name}`"
                ));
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
        file: Option<&Path>,
    ) -> Result<GrammarFiles, Unavailable> {
        let place = grammar::place(name, grammar, file).map_err(|error| {
            Unavailable::Broken(format!(
                "the `{name}` grammar: {}",
                cli_config::one_line(&error)
            ))
        })?;
        self.cached(name, &place.folder)
    }

    /// The files `wend grammar build` put in the cache for the grammar `name` at `revision`.
    fn cached(&self, name: &str, revision: &str) -> Result<GrammarFiles, Unavailable> {
        let cache = self.cache.as_deref().ok_or(Unavailable::NotBuilt)?;
        let directory = grammar::cache_directory(cache, name, revision);
        let wasm_path = directory.join(grammar::WASM_FILE);
        if !wasm_path.exists() {
            return Err(Unavailable::NotBuilt);
        }
        Ok(GrammarFiles {
            wasm: read(&wasm_path)?,
            highlights: read(&directory.join(grammar::HIGHLIGHTS_FILE))?,
            injections: read_if_there(&directory.join(grammar::INJECTIONS_FILE))?,
            overlays: Box::default(),
        })
    }
}

/// Says which overlay of which language names a grammar that `grammars` doesn't have, or parses
/// no kind of node, since either is a mistake in the config that would show as no colors.
fn check_overlays(entries: &BTreeMap<String, Entry>, grammars: &Grammars) -> anyhow::Result<()> {
    for (tag, entry) in entries {
        for overlay in &entry.overlays {
            let name = &overlay.grammar;
            anyhow::ensure!(
                grammars.get(name).is_some(),
                "the language `{tag}` overlays the grammar `{name}`, which the config doesn't have"
            );
            anyhow::ensure!(
                !overlay.on.is_empty(),
                "the overlay `{name}` of the language `{tag}` says no kind of node to parse in `on`"
            );
        }
    }
    Ok(())
}

/// Says which language lists a server that `servers` doesn't have, which would only show as no
/// diagnostics and no reason why.
fn check_servers(entries: &BTreeMap<String, Entry>, servers: &Servers) -> anyhow::Result<()> {
    for (tag, entry) in entries {
        for name in &entry.servers {
            anyhow::ensure!(
                servers.get(name).is_some(),
                "the language `{tag}` lists the server `{name}`, which the config doesn't have"
            );
        }
    }
    Ok(())
}

/// Why a grammar can't be given to the editor.
#[derive(Debug)]
enum Unavailable {
    /// Nothing is in the cache for it yet.
    NotBuilt,
    /// There is something, and it can't be read.
    Broken(String),
}

/// Reads the file at `path`, or nothing when there is none, as for a grammar with no injections.
fn read_if_there(path: &Path) -> Result<Box<[u8]>, Unavailable> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes.into_boxed_slice()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Box::default()),
        Err(error) => Err(Unavailable::Broken(format!(
            "cannot read {}: {error}",
            path.display()
        ))),
    }
}

/// Reads the file at `path`.
fn read(path: &Path) -> Result<Box<[u8]>, Unavailable> {
    fs::read(path)
        .map(Vec::into_boxed_slice)
        .map_err(|error| Unavailable::Broken(format!("cannot read {}: {error}", path.display())))
}

/// Returns the value of the setting `name` for the file `path`. A command that fails, takes too
/// long or prints what isn't a value is a warning, and the setting is left out.
fn setting<T: Parse>(
    setting: Option<&Resolvable<T>>,
    path: Option<&Path>,
    name: &str,
    warnings: &mut Vec<String>,
) -> Option<T> {
    match resolve::resolve(setting?, path) {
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
                Input::Message(Message::Failed(Failure::Settings { reason, .. })) => {
                    reason.to_string()
                }
                other => panic!("not a warning: {other:?}"),
            })
            .collect()
    }

    const PYTHON: &str = "[languages.python]\nendings = [\".py\"]\n\
         [grammars.python.git]\nurl = \"https://x/python\"\nrev = \"abc123\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";

    #[test]
    fn a_language_is_shown_with_the_first_server_it_lists() {
        let config = "[servers.one]\ncommand = \"1\"\n[servers.two]\ncommand = \"2\"\n\
                      [languages.x]\nservers = [\"two\", \"one\"]\n";
        let grammars = Config::parse(config).unwrap().grammars;
        let languages = Languages::new(config, grammars, None).unwrap();

        let (name, server) = languages.server_of("x").unwrap();

        assert_eq!((name, &*server.command), ("two", "2"));
        assert!(languages.server_of("unknown").is_none(), "no such language");
    }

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

    /// Python with an overlay of the grammar `inner`, over the nodes called `string`.
    const OVERLAID: &str = "[languages.python]\nendings = [\".py\"]\noverlays = [{ grammar = \"inner\", on = [\"string\"] }]\n\
         [grammars.python.git]\nurl = \"https://x/python\"\nrev = \"abc123\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n\
         [grammars.inner]\ninherits = \"python\"\n[grammars.inner.git]\nrev = \"def456\"\n";

    #[test]
    fn the_grammars_that_overlay_a_language_are_read_from_the_cache_with_it() {
        let cache = Folder::new("overlaid");
        built(&cache.0, "python", "abc123", b"wasm");
        built(&cache.0, "inner", "def456", b"inner wasm");

        let inputs = asked_with(
            &languages(OVERLAID, Some(cache.0.clone())),
            "python",
            Path::new("a.py"),
        );

        let overlays = &files_of(&inputs).overlays;
        assert_eq!(overlays.len(), 1);
        assert_eq!(overlays[0].tag.as_str(), "inner");
        assert_eq!(&*overlays[0].wasm, b"inner wasm");
        assert_eq!(&*overlays[0].on, [Box::<str>::from("string")]);
        assert_eq!(inputs.len(), 1, "nothing to warn about");
    }

    #[test]
    fn an_overlay_that_isnt_built_is_a_warning_and_the_language_loads_without_it() {
        let cache = Folder::new("overlay-not-built");
        built(&cache.0, "python", "abc123", b"wasm");

        let inputs = asked_with(
            &languages(OVERLAID, Some(cache.0.clone())),
            "python",
            Path::new("a.py"),
        );

        assert_eq!(
            &*files_of(&inputs).wasm,
            b"wasm",
            "its own grammar is there"
        );
        assert!(files_of(&inputs).overlays.is_empty());
        assert_eq!(
            warnings(&inputs),
            ["the `inner` grammar isn't built, run `wend grammar build inner`"]
        );
    }

    #[test]
    fn an_overlay_is_not_used_when_the_language_has_no_grammar_built() {
        let cache = Folder::new("overlay-no-root");
        built(&cache.0, "inner", "def456", b"inner wasm");

        let inputs = asked_with(
            &languages(OVERLAID, Some(cache.0.clone())),
            "python",
            Path::new("a.py"),
        );

        assert!(
            matches!(&inputs[0], Input::Language { grammar: None, .. }),
            "an overlay needs the grammar it overlays"
        );
    }

    #[test]
    fn an_overlay_of_a_grammar_the_config_doesnt_have_is_an_error() {
        let text = "[languages.python]\nendings = [\".py\"]\noverlays = [{ grammar = \"nowhere\", on = [\"string\"] }]\n";
        let grammars = Config::parse(text).unwrap().grammars;

        let error = Languages::new(text, grammars, None).unwrap_err();

        assert!(
            error.to_string().contains("`nowhere`"),
            "it names the grammar: {error}"
        );
    }

    #[test]
    fn an_overlay_that_parses_no_kind_of_node_is_an_error() {
        let text = OVERLAID.replace("on = [\"string\"]", "on = []");
        let grammars = Config::parse(&text).unwrap().grammars;

        let error = Languages::new(&text, grammars, None).unwrap_err();

        assert!(
            error.to_string().contains("`on`"),
            "it says what is missing: {error}"
        );
    }

    #[test]
    fn the_grammars_to_build_for_a_language_include_the_ones_that_overlay_it() {
        let names: Vec<_> = languages(OVERLAID, None)
            .grammar_names()
            .into_iter()
            .filter(|(tag, _)| tag == "python")
            .map(|(_, name)| name.unwrap())
            .collect();

        assert_eq!(names, ["python", "inner"]);
    }

    fn asked_for_grammar(languages: &Languages, tag: &str) -> Vec<Input> {
        let (sender, receiver) = mpsc::channel();
        languages.ask_grammar(LanguageTag::new(tag), &sender);
        drop(sender);
        receiver.iter().collect()
    }

    #[test]
    fn a_grammar_alone_comes_with_its_injections_and_overlays_and_says_nothing_of_widths() {
        let cache = Folder::new("grammar-alone");
        built(&cache.0, "python", "abc123", b"wasm");
        built(&cache.0, "inner", "def456", b"inner wasm");
        fs::write(cache.0.join("python/abc123/injections.scm"), b"(query)").unwrap();

        let inputs = asked_for_grammar(&languages(OVERLAID, Some(cache.0.clone())), "python");

        let [Input::Grammar { tag, grammar }] = &inputs[..] else {
            panic!("one answer, which is the grammar and nothing else: {inputs:?}");
        };
        let files = grammar.as_ref().expect("it is built");
        assert_eq!(tag.as_str(), "python");
        assert_eq!(&*files.wasm, b"wasm");
        assert_eq!(&*files.injections, b"(query)");
        assert_eq!(files.overlays.len(), 1, "what overlays it comes with it");
    }

    #[test]
    fn a_grammar_alone_runs_none_of_the_commands_that_need_a_file() {
        let config = PYTHON.replace(
            "endings = [\".py\"]\n",
            "endings = [\".py\"]\nmax_width = { command = \"exit 1\" }\n",
        );
        let cache = Folder::new("no-commands");
        built(&cache.0, "python", "abc123", b"wasm");
        let languages = languages(&config, Some(cache.0.clone()));

        let for_a_file = asked_with(&languages, "python", Path::new("a.py"));
        let alone = asked_for_grammar(&languages, "python");

        assert_eq!(
            warnings(&for_a_file).len(),
            1,
            "a command that fails is a warning when there is a file to run it for"
        );
        assert_eq!(
            alone.len(),
            1,
            "and there is nothing to warn about without one"
        );
    }

    #[test]
    fn a_grammar_that_isnt_built_is_none_and_a_warning() {
        let cache = Folder::new("alone-not-built");

        let inputs = asked_for_grammar(&languages(PYTHON, Some(cache.0.clone())), "python");

        assert!(matches!(&inputs[0], Input::Grammar { grammar: None, .. }));
        assert_eq!(
            inputs[1..]
                .iter()
                .map(|input| match input {
                    Input::Message(Message::Failed(Failure::Settings { reason, .. })) =>
                        reason.to_string(),
                    other => panic!("not a warning: {other:?}"),
                })
                .collect::<Vec<_>>(),
            ["the `python` grammar isn't built, run `wend grammar build python`"]
        );
    }

    #[test]
    fn a_language_the_config_has_no_entry_for_has_no_grammar_to_give() {
        let inputs = asked_for_grammar(&languages(PYTHON, None), "klingon");

        assert!(matches!(
            &inputs[..],
            [Input::Grammar { grammar: None, .. }]
        ));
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
            Input::Message(Message::Failed(Failure::Settings { .. }))
        ));
    }

    #[test]
    fn a_language_that_lists_a_server_the_config_does_not_have_is_an_error() {
        let text = "[languages.x]\nendings = [\".x\"]\nservers = [\"nope\"]\n";
        let error = Languages::new(text, Config::default().grammars, None).unwrap_err();

        assert!(
            format!("{error:#}").contains("lists the server `nope`"),
            "the language and the name are said, got {error:#}"
        );
    }

    #[test]
    fn a_language_may_list_a_server_the_config_has() {
        let text = "[servers.mine]\ncommand = \"mine\"\n\
                    [languages.x]\nendings = [\".x\"]\nservers = [\"mine\"]\n";

        assert!(Languages::new(text, Config::default().grammars, None).is_ok());
        assert!(
            Languages::new("", Config::default().grammars, None).is_ok(),
            "the default config lists rust-analyzer for rust, and has it"
        );
    }

    #[test]
    fn a_server_with_a_setting_nobody_knows_is_an_error() {
        let text = "[servers.mine]\ncommand = \"mine\"\nroot = [\"x\"]\n";

        assert!(Languages::new(text, Config::default().grammars, None).is_err());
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
                Some(Resolvable::Fixed(tag.as_str().into())),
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

    #[test]
    fn out_of_range_widths_emit_a_warning() {
        let config = "[languages.rust]\nmax_width = 0\ntab_width = 0\n";
        let inputs = asked(config, "rust", Path::new("a.rs"));
        let warnings: Vec<_> = inputs
            .iter()
            .filter_map(|input| {
                if let Input::Message(Message::Failed(Failure::Settings { reason, .. })) = input {
                    Some(&**reason)
                } else {
                    None
                }
            })
            .collect();
        assert!(
            warnings.iter().any(|warning| warning.contains("max_width"))
                && warnings.iter().any(|warning| warning.contains("tab_width")),
            "zero max_width and tab_width must emit warnings: {warnings:?}"
        );
    }
}
