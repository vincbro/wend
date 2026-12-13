use std::{
    collections::{BTreeMap, HashSet},
    result,
    str::FromStr,
};

use serde::Deserialize;

use super::{Error, Resolvable, Result};

/// How a grammar is got: which of its tables is the one in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// A git repository at a pinned commit, which is fetched and then built.
    Git,
    /// A folder on this machine, which is built.
    Source,
    /// Files that are already built.
    Path,
}

impl FromStr for Mode {
    type Err = &'static str;

    fn from_str(name: &str) -> result::Result<Self, Self::Err> {
        match name {
            "git" => Ok(Self::Git),
            "source" => Ok(Self::Source),
            "path" => Ok(Self::Path),
            _ => Err("a mode is git, source or path"),
        }
    }
}

/// One part of the highlights of a grammar, which are joined in the order they are listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// A query file, relative to the root of the checkout or the folder, or an exact path.
    File(Box<str>),
    /// The highlights of another grammar as it was built, written `name:highlights`. The grammar
    /// has to be built before this one, which `wend grammar build` sees to.
    Built(Box<str>),
}

/// How the files of a grammar come out of a checkout or a folder: the command that builds the
/// wasm, if there is one, and where the wasm and the highlights are afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    /// Runs in the root of the checkout or the folder. None when the wasm is in it already.
    pub command: Option<Box<str>>,
    /// The compiled grammar, relative to the root.
    pub wasm: Resolvable<Box<str>>,
    /// The parts of the highlights, joined in this order.
    pub highlights: Box<[Part]>,
    /// The query files of the injections, joined in this order, none for a grammar with no
    /// injections. They name the text of the grammar that another language is written in.
    pub injections: Box<[Box<str>]>,
}

/// A git repository, which is fetched and built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Git {
    pub url: Resolvable<Box<str>>,
    /// The commit, which makes a build the same everywhere.
    pub revision: Resolvable<Box<str>>,
    pub build: Build,
}

/// A folder on this machine, which is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub directory: Resolvable<Box<str>>,
    pub build: Build,
}

/// Files that are already built, by exact path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Files {
    pub wasm: Resolvable<Box<str>>,
    /// The parts of the highlights, joined in this order.
    pub highlights: Box<[Part]>,
    /// The query files of the injections, joined in this order.
    pub injections: Box<[Box<str>]>,
}

/// A tree-sitter grammar the config names. It can have a table for each way of getting it, which
/// are independent of each other, and `mode` says which is in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grammar {
    pub mode: Resolvable<Mode>,
    pub git: Option<Git>,
    pub source: Option<Source>,
    pub path: Option<Files>,
}

/// `queries/highlights.scm`, or a list of files.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Highlights {
    One(Box<str>),
    Many(Vec<Box<str>>),
}

/// What a table of a root that is built says. The default config has put its defaults under it
/// before it is read, so a table that leaves one out has it all the same.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGit {
    url: Resolvable<Box<str>>,
    #[serde(rename = "rev")]
    revision: Resolvable<Box<str>>,
    build: Box<str>,
    wasm: Resolvable<Box<str>>,
    highlights: Highlights,
    #[serde(default)]
    injections: Option<Highlights>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSource {
    directory: Resolvable<Box<str>>,
    build: Box<str>,
    wasm: Resolvable<Box<str>>,
    highlights: Highlights,
    #[serde(default)]
    injections: Option<Highlights>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFiles {
    wasm: Option<Resolvable<Box<str>>>,
    highlights: Option<Highlights>,
    #[serde(default)]
    injections: Option<Highlights>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    #[serde(rename = "use")]
    mode: Option<Resolvable<Mode>>,
    git: Option<RawGit>,
    source: Option<RawSource>,
    path: Option<RawFiles>,
}

/// The grammars the config names, by name. A language says which one it is highlighted with.
///
/// After every public call each grammar has a table for its mode when that is known, a build
/// command only goes with the wasm it writes, and the gaps a table leaves are filled in.
/// `try_from` refuses anything else.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "BTreeMap<Box<str>, Entry>")]
pub struct Grammars {
    grammars: BTreeMap<Box<str>, Grammar>,
}

impl Grammars {
    /// Returns the grammar called `name`, none when the config names no such grammar.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Grammar> {
        self.grammars.get(name)
    }

    /// Returns every grammar, by name.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Grammar)> {
        self.grammars
            .iter()
            .map(|(name, grammar)| (&**name, grammar))
    }
}

impl TryFrom<BTreeMap<Box<str>, Entry>> for Grammars {
    type Error = Error;

    fn try_from(entries: BTreeMap<Box<str>, Entry>) -> Result<Self> {
        let grammars = entries
            .into_iter()
            .map(|(name, entry)| Ok((name.clone(), grammar(&name, entry)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let grammars = Self { grammars };
        grammars.check_references()?;
        Ok(grammars)
    }
}

impl Grammars {
    /// Checks that each grammar a highlights entry names is there, and that no grammar is built
    /// from itself through the ones it names.
    fn check_references(&self) -> Result<()> {
        let mut done = HashSet::new();
        for (name, grammar) in self.iter() {
            let missing = grammar
                .references()
                .find(|refers| self.get(refers).is_none());
            if let Some(refers) = missing {
                return Err(Error::GrammarRefMissing {
                    name: name.into(),
                    refers: refers.into(),
                });
            }
            self.check_no_loop(&mut vec![name], &mut done)?;
        }
        Ok(())
    }

    /// Follows the references of the last grammar of `path`, which is the way to it from where
    /// the walk began, and fails when one leads back to a grammar on the way. Grammars already
    /// in `done` were proved acyclic on an earlier branch and are skipped.
    fn check_no_loop<'a>(
        &'a self,
        path: &mut Vec<&'a str>,
        done: &mut HashSet<&'a str>,
    ) -> Result<()> {
        let Some(&last) = path.last() else {
            return Ok(());
        };
        if done.contains(last) {
            return Ok(());
        }
        let Some(grammar) = self.get(last) else {
            return Ok(());
        };
        for refers in grammar.references() {
            if path.contains(&refers) {
                return Err(Error::GrammarRefLoop(refers.into()));
            }
            if done.contains(refers) {
                continue;
            }
            path.push(refers);
            let checked = self.check_no_loop(path, done);
            path.pop();
            checked?;
        }
        done.insert(last);
        Ok(())
    }
}

impl Grammar {
    /// The parts of the highlights of the table this grammar has for `mode`, none when it has no
    /// such table.
    #[must_use]
    pub fn highlights(&self, mode: Mode) -> Option<&[Part]> {
        match mode {
            Mode::Git => self.git.as_ref().map(|git| &*git.build.highlights),
            Mode::Source => self.source.as_ref().map(|source| &*source.build.highlights),
            Mode::Path => self.path.as_ref().map(|path| &*path.highlights),
        }
    }

    /// The query files of the injections of the table this grammar has for `mode`, none when it
    /// has no such table.
    #[must_use]
    pub fn injections(&self, mode: Mode) -> Option<&[Box<str>]> {
        match mode {
            Mode::Git => self.git.as_ref().map(|git| &*git.build.injections),
            Mode::Source => self.source.as_ref().map(|source| &*source.build.injections),
            Mode::Path => self.path.as_ref().map(|path| &*path.injections),
        }
    }

    /// The grammars the highlights of any of its tables name.
    fn references(&self) -> impl Iterator<Item = &str> {
        [Mode::Git, Mode::Source, Mode::Path]
            .into_iter()
            .filter_map(|mode| self.highlights(mode))
            .flatten()
            .filter_map(|part| match part {
                Part::Built(name) => Some(&**name),
                Part::File(_) => None,
            })
    }
}

/// Checks the tables of the grammar `name` and reads them.
fn grammar(name: &str, entry: Entry) -> Result<Grammar> {
    let git = entry.git.map(|git| git_of(name, git)).transpose()?;
    let source = entry
        .source
        .map(|source| source_of(name, source))
        .transpose()?;
    let path = entry.path.map(|path| files(name, path)).transpose()?;
    let has = |mode: Mode| match mode {
        Mode::Git => git.is_some(),
        Mode::Source => source.is_some(),
        Mode::Path => path.is_some(),
    };
    let mode = mode(name, entry.mode, has)?;
    Ok(Grammar {
        mode,
        git,
        source,
        path,
    })
}

fn git_of(name: &str, git: RawGit) -> Result<Git> {
    Ok(Git {
        url: git.url,
        revision: git.revision,
        build: build(name, git.build, git.wasm, git.highlights, git.injections)?,
    })
}

fn source_of(name: &str, source: RawSource) -> Result<Source> {
    Ok(Source {
        directory: source.directory,
        build: build(
            name,
            source.build,
            source.wasm,
            source.highlights,
            source.injections,
        )?,
    })
}

/// The mode the grammar `name` uses: the one it says, or its only table.
fn mode(
    name: &str,
    said: Option<Resolvable<Mode>>,
    has: impl Fn(Mode) -> bool,
) -> Result<Resolvable<Mode>> {
    match said {
        // A command says its mode when the grammar is asked for, which is too late to check
        Some(Resolvable::Fixed(mode)) if !has(mode) => Err(Error::GrammarModeMissing {
            name: name.into(),
            mode: mode_name(mode),
        }),
        Some(said) => Ok(said),
        None => match (has(Mode::Git), has(Mode::Source), has(Mode::Path)) {
            (true, false, false) => Ok(Resolvable::Fixed(Mode::Git)),
            (false, true, false) => Ok(Resolvable::Fixed(Mode::Source)),
            (false, false, true) => Ok(Resolvable::Fixed(Mode::Path)),
            (false, false, false) => Err(Error::GrammarNoTable(name.into())),
            _ => {
                let tables: Vec<&str> = [Mode::Git, Mode::Source, Mode::Path]
                    .into_iter()
                    .filter(|mode| has(*mode))
                    .map(mode_name)
                    .collect();
                Err(Error::GrammarWhichMode {
                    name: name.into(),
                    tables: tables.join(" and ").into(),
                })
            }
        },
    }
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Git => "git",
        Mode::Source => "source",
        Mode::Path => "path",
    }
}

/// Reads the build of a table, in which an empty command is no command: the wasm is in the root
/// already.
fn build(
    name: &str,
    command: Box<str>,
    wasm: Resolvable<Box<str>>,
    highlights: Highlights,
    injections: Option<Highlights>,
) -> Result<Build> {
    Ok(Build {
        command: Some(command).filter(|command| !command.trim().is_empty()),
        wasm,
        highlights: parts(name, highlights)?,
        injections: query_files(injections),
    })
}

/// Reads the table of files that are built: both the wasm and the highlights have to be said.
fn files(name: &str, files: RawFiles) -> Result<Files> {
    let missing = |field| Error::GrammarMissing {
        name: name.into(),
        field,
    };
    Ok(Files {
        wasm: files.wasm.ok_or_else(|| missing("wasm"))?,
        highlights: parts(name, files.highlights.ok_or_else(|| missing("highlights"))?)?,
        injections: query_files(files.injections),
    })
}

/// The files of a query that has no entry of another grammar's, such as the injections: none
/// when the table says nothing.
fn query_files(entries: Option<Highlights>) -> Box<[Box<str>]> {
    match entries {
        None => Box::default(),
        Some(Highlights::One(entry)) => Box::new([entry]),
        Some(Highlights::Many(entries)) => entries.into(),
    }
}

/// Reads the entries of the highlights of the grammar `name`.
fn parts(name: &str, highlights: Highlights) -> Result<Box<[Part]>> {
    let entries = match highlights {
        Highlights::One(entry) => vec![entry],
        Highlights::Many(entries) => entries,
    };
    entries.into_iter().map(|entry| part(name, entry)).collect()
}

/// An entry is a file, or `name:highlights`, which is another grammar's. Another word after the
/// colon is an error, since nothing else of another grammar can be asked for.
fn part(name: &str, entry: Box<str>) -> Result<Part> {
    match entry.split_once(':') {
        None => Ok(Part::File(entry)),
        Some((grammar, "highlights")) if !grammar.is_empty() => Ok(Part::Built(grammar.into())),
        Some(_) => Err(Error::GrammarPart {
            name: name.into(),
            entry,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;
    use crate::config::Config;

    /// What a table of a root that is built has to say besides where it is.
    const BUILT: &str = "build = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";

    fn file(name: &str) -> Part {
        Part::File(name.into())
    }

    fn parsed(text: &str) -> Result<Config> {
        Config::parse(text)
    }

    fn grammar_of(text: &str) -> Grammar {
        parsed(text).unwrap().grammars.get("x").unwrap().clone()
    }

    fn git(extra: &str) -> String {
        format!("[grammars.x.git]\nurl = \"u\"\nrev = \"r\"\n{BUILT}{extra}")
    }

    #[test]
    fn the_default_config_names_the_rust_grammar_with_its_build() {
        let config = Config::default();

        let grammar = config.grammars.get("rust").unwrap();
        let git = grammar.git.as_ref().unwrap();
        assert_eq!(grammar.mode, Resolvable::Fixed(Mode::Git), "its only table");
        assert!(matches!(&git.url, Resolvable::Fixed(url) if url.contains("tree-sitter-rust")));
        assert!(matches!(&git.revision, Resolvable::Fixed(revision) if revision.len() == 40));
        assert_eq!(
            git.build.command.as_deref(),
            Some("tree-sitter build --wasm --output grammar.wasm"),
            "the build is written in the default config, not in the code"
        );
        assert_eq!(git.build.wasm, Resolvable::Fixed("grammar.wasm".into()));
        assert_eq!(&*git.build.highlights, [file("queries/highlights.scm")]);
    }

    #[test]
    fn every_grammar_of_the_default_config_is_pinned_to_a_full_commit_and_builds_itself() {
        for (name, grammar) in Config::default().grammars.iter() {
            let git = grammar.git.as_ref().expect(name);
            let Resolvable::Fixed(revision) = &git.revision else {
                panic!("{name}: the commit is a command");
            };
            assert!(
                revision.len() == 40 && revision.bytes().all(|byte| byte.is_ascii_hexdigit()),
                "{name}: `{revision}` is not a full commit, so the build could change"
            );
            assert!(git.build.command.is_some(), "{name} builds");
        }
    }

    #[test]
    fn a_grammar_that_inherits_a_template_says_only_where_it_is() {
        let config = parsed(
            "[grammars.x]\ninherits = \"_git\"\n[grammars.x.git]\nurl = \"u\"\nrev = \"r\"\n",
        )
        .unwrap();

        let build = &config
            .grammars
            .get("x")
            .unwrap()
            .git
            .as_ref()
            .unwrap()
            .build;
        assert_eq!(
            build.command.as_deref(),
            Some("tree-sitter build --wasm --output grammar.wasm"),
            "the build comes from the template of the default config"
        );
        assert!(
            config.grammars.get("_git").is_none(),
            "the template is not a grammar"
        );
    }

    #[test]
    fn a_grammar_can_inherit_another_and_change_only_what_differs() {
        let config = parsed(
            "[grammars.rust-local]\ninherits = \"rust\"\nuse = \"source\"\n\
             [grammars.rust-local.source]\ndirectory = \"~/rust\"\n\
             build = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n",
        )
        .unwrap();

        let local = config.grammars.get("rust-local").unwrap();
        assert_eq!(
            local.mode,
            Resolvable::Fixed(Mode::Source),
            "its own backend"
        );
        assert!(
            local.git.is_some(),
            "and rust's git table, which it keeps for switching back"
        );
    }

    #[test]
    fn a_table_says_its_build_and_where_the_files_are() {
        let grammar = grammar_of(&git(""));

        let build = grammar.git.unwrap().build;
        assert_eq!(build.command.as_deref(), Some("make"));
        assert_eq!(build.wasm, Resolvable::Fixed("x.wasm".into()));
        assert_eq!(&*build.highlights, [file("h.scm")]);
    }

    #[test]
    fn a_table_that_leaves_out_its_build_or_its_files_is_an_error() {
        for left_out in ["build", "wasm", "highlights"] {
            let kept = BUILT
                .split_inclusive('\n')
                .filter(|line| !line.starts_with(left_out))
                .collect::<String>();
            let text = format!("[grammars.x.git]\nurl = \"u\"\nrev = \"r\"\n{kept}");

            let error = parsed(&text).unwrap_err();

            assert!(
                format!("{error:?}").contains(left_out),
                "{left_out}: {error:?}"
            );
        }
    }

    #[test]
    fn an_empty_build_is_no_build_for_a_repository_that_holds_the_wasm() {
        let grammar = grammar_of(
            "[grammars.x.git]\nurl = \"u\"\nrev = \"r\"\nbuild = \"\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n",
        );

        assert_eq!(grammar.git.unwrap().build.command, None, "nothing to run");
    }

    #[test]
    fn a_source_table_has_the_same_build_in_place_of_a_url_and_a_commit() {
        let grammar = grammar_of(&format!(
            "[grammars.x.source]\ndirectory = \"~/x\"\n{BUILT}"
        ));

        let source = grammar.source.unwrap();
        assert_eq!(source.directory, Resolvable::Fixed("~/x".into()));
        assert_eq!(source.build.command.as_deref(), Some("make"));
    }

    #[test]
    fn the_highlights_are_a_file_or_a_list() {
        let one = grammar_of("[grammars.x.path]\nwasm = \"a\"\nhighlights = \"h.scm\"\n");
        let many =
            grammar_of("[grammars.x.path]\nwasm = \"a\"\nhighlights = [\"a.scm\", \"b.scm\"]\n");

        assert_eq!(&*one.path.unwrap().highlights, [file("h.scm")]);
        assert_eq!(
            &*many.path.unwrap().highlights,
            [file("a.scm"), file("b.scm")]
        );
    }

    #[test]
    fn an_entry_of_the_highlights_can_name_the_highlights_of_another_grammar() {
        let config = parsed(
            "[grammars.base.git]\nurl = \"u\"\nrev = \"r\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"b.scm\"\n\
             [grammars.x.git]\nurl = \"u\"\nrev = \"r\"\nbuild = \"make\"\nwasm = \"x.wasm\"\n\
             highlights = [\"base:highlights\", \"h.scm\"]\n",
        )
        .unwrap();

        let x = config.grammars.get("x").unwrap();
        assert_eq!(
            x.highlights(Mode::Git),
            Some(&[Part::Built("base".into()), file("h.scm")][..]),
            "the other grammar first, then its own, which wins where they overlap"
        );
    }

    #[test]
    fn an_entry_that_names_another_grammar_has_to_name_one_the_config_has() {
        let error =
            parsed(&git("").replace("highlights = \"h.scm\"", "highlights = \"nope:highlights\""))
                .unwrap_err();

        assert!(format!("{error:?}").contains("nope"), "{error:?}");
    }

    #[test]
    fn only_the_highlights_of_another_grammar_can_be_named() {
        let error = parsed(&git("").replace(
            "highlights = \"h.scm\"",
            "highlights = \"rust:queries/x.scm\"",
        ))
        .unwrap_err();

        assert!(
            format!("{error:?}").contains("name:highlights"),
            "{error:?}"
        );
    }

    #[test]
    fn grammars_that_name_each_other_in_a_circle_or_themselves_are_an_error() {
        let table = |name: &str, refers: &str| {
            format!(
                "[grammars.{name}.git]\nurl = \"u\"\nrev = \"r\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"{refers}:highlights\"\n"
            )
        };

        assert!(parsed(&table("x", "x")).is_err(), "itself");
        assert!(
            parsed(&format!("{}{}", table("x", "y"), table("y", "x"))).is_err(),
            "in a circle"
        );
    }

    #[test]
    fn a_table_of_files_that_are_built_has_to_name_them_all() {
        assert!(parsed("[grammars.x.path]\nhighlights = \"h.scm\"\n").is_err());
        assert!(parsed("[grammars.x.path]\nwasm = \"a\"\n").is_err());
    }

    #[test]
    fn the_tables_are_independent_and_use_says_which_is_in_use() {
        let grammar = grammar_of(&format!(
            "[grammars.x]\nuse = \"source\"\n{}[grammars.x.source]\ndirectory = \"~/x\"\n{BUILT}",
            git("")
        ));

        assert_eq!(grammar.mode, Resolvable::Fixed(Mode::Source));
        assert!(grammar.git.is_some(), "the other table is kept for later");
    }

    #[test]
    fn several_tables_with_no_use_is_an_error() {
        let error = parsed(&format!(
            "{}[grammars.x.source]\ndirectory = \"d\"\n{BUILT}",
            git("")
        ))
        .unwrap_err();

        // The words are in what caused the error, which a message shows after the first line
        let said = format!("{error:?}");
        assert!(said.contains("git and source tables"), "{said}");
        assert!(said.contains("add `use ="), "it says what to add: {said}");
    }

    #[test]
    fn a_grammar_with_no_table_or_a_mode_without_its_table_is_an_error() {
        let path = "[grammars.x.path]\nwasm = \"a\"\nhighlights = \"h\"\n";
        assert!(parsed("[grammars.x]\n").is_err());
        assert!(parsed(&format!("[grammars.x]\nuse = \"git\"\n{path}")).is_err());
        assert!(parsed(&format!("[grammars.x]\nuse = \"nope\"\n{path}")).is_err());
    }

    #[test]
    fn a_mode_can_be_a_command_which_is_checked_when_it_runs() {
        let grammar = grammar_of(
            "[grammars.x]\nuse = { command = \"echo path\" }\n\
             [grammars.x.path]\nwasm = \"a\"\nhighlights = \"h\"\n",
        );

        assert_eq!(grammar.mode, Resolvable::Command("echo path".into()));
    }

    #[test]
    fn a_setting_nobody_reads_is_an_error() {
        assert!(parsed(&git("branch = \"main\"\n")).is_err());
    }

    #[test]
    fn a_table_of_the_default_config_can_be_changed_field_by_field() {
        let config = parsed("[grammars.rust.git]\nrev = \"abc\"\nbuild = \"\"\n").unwrap();

        let git = config.grammars.get("rust").unwrap().git.as_ref().unwrap();
        assert_eq!(git.revision, Resolvable::Fixed("abc".into()));
        assert_eq!(
            git.build.command, None,
            "turned off, for a wasm in the repository"
        );
        assert!(matches!(&git.url, Resolvable::Fixed(url) if url.contains("tree-sitter-rust")));
        assert_eq!(
            &*git.build.highlights,
            [file("queries/highlights.scm")],
            "kept"
        );
    }

    #[test]
    fn a_grammar_has_no_injections_unless_it_says_so() {
        let grammar = Config::default().grammars.get("rust").unwrap().clone();

        assert!(grammar.git.unwrap().build.injections.is_empty());
    }

    #[test]
    fn the_injections_are_a_file_or_a_list_and_empty_says_none() {
        let injections = |text: &str| {
            let path = format!("[grammars.x.path]\nwasm = \"a\"\nhighlights = \"h.scm\"\n{text}");
            grammar_of(&path).path.unwrap().injections
        };

        assert!(injections("").is_empty(), "left out");
        assert_eq!(&*injections("injections = \"i.scm\"\n"), ["i.scm".into()]);
        assert_eq!(
            &*injections("injections = [\"a.scm\", \"b.scm\"]\n"),
            ["a.scm".into(), "b.scm".into()]
        );
        assert!(injections("injections = []\n").is_empty(), "a list of none");
    }

    #[test]
    fn the_default_config_gives_markdown_and_html_their_injections() {
        let config = Config::default();
        let of = |name: &str| {
            config
                .grammars
                .get(name)
                .unwrap()
                .git
                .as_ref()
                .unwrap()
                .build
                .injections
                .clone()
        };

        assert_eq!(
            &*of("markdown"),
            ["tree-sitter-markdown/queries/injections.scm".into()]
        );
        assert_eq!(&*of("html"), ["queries/injections.scm".into()]);
        assert!(
            of("markdown_inline").is_empty(),
            "the inline grammar is no host"
        );
    }

    #[test]
    fn diamond_reference_graph_validates_in_linear_time() {
        let mut toml = String::new();
        for layer in 0..30 {
            let next = layer + 1;
            writeln!(
                toml,
                "[grammars.g{layer}.path]\nwasm = \"x.wasm\"\nhighlights = \
                 [\"g{next}a:highlights\", \"g{next}b:highlights\"]"
            )
            .unwrap();
            writeln!(
                toml,
                "[grammars.g{next}a.path]\nwasm = \"x.wasm\"\nhighlights = \"g{next}:highlights\""
            )
            .unwrap();
            writeln!(
                toml,
                "[grammars.g{next}b.path]\nwasm = \"x.wasm\"\nhighlights = \"g{next}:highlights\""
            )
            .unwrap();
        }
        toml.push_str("[grammars.g30.path]\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n");

        assert!(parsed(&toml).is_ok(), "acyclic diamond DAG validates fast");

        // Adding a back-edge still detects a cycle
        let cyclic = toml.replace(
            "[grammars.g30.path]\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n",
            "[grammars.g30.path]\nwasm = \"x.wasm\"\nhighlights = \"g0:highlights\"\n",
        );
        let error = parsed(&cyclic).unwrap_err();
        assert!(
            format!("{error:?}").contains("g0"),
            "a cycle through a diamond DAG is still rejected: {error:?}"
        );
    }
}
