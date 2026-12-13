//! `wend grammar`: builds the grammars of the config into the cache the editor reads, says what
//! is built, and removes what the config no longer names.
//!
//! A grammar is built the way its mode says. `git` is fetched into a checkout that is kept
//! between builds, `source` is a folder of the user's, and both run their `build` command in
//! the root and take the wasm and the highlights from it. `path` is files that are built
//! already, which are only copied. What comes out is tried (the wasm is loaded and the query
//! compiled against it) before it is put in the cache, and it is put there in one step, so a
//! build that fails leaves the cache as it was.
//!
//! The commands come only from the user's own config, run through `sh -c` (Unix only for now).

use std::{
    env, fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    process::{self, Command, Stdio},
};

use anyhow::{Context, Result, anyhow, bail};
use wend_core::{
    config::{Build, Config, Files, Grammar, Mode, Part},
    syntax::{LanguageTag, Loader},
};

use crate::{config, language::Languages, resolve};

/// The compiled grammar file name inside a cached grammar folder.
pub(crate) const WASM_FILE: &str = "grammar.wasm";
/// The highlights query file name inside a cached grammar folder.
pub(crate) const HIGHLIGHTS_FILE: &str = "highlights.scm";
/// The injections query file name inside a cached grammar folder.
pub(crate) const INJECTIONS_FILE: &str = "injections.scm";
/// The cache subfolder for `source` and `path` grammars (a `git` grammar uses its commit).
const LOCAL_FOLDER: &str = "local";

/// Says a line of progress.
fn say(line: &str) {
    drop(writeln!(io::stdout(), "{line}"));
}

/// Says a line about something that went wrong, which the build goes on past.
fn complain(line: &str) {
    drop(writeln!(io::stderr(), "{line}"));
}

/// Which grammars a build is for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Which {
    /// The ones named on the command line.
    Named(Box<[Box<str>]>),
    /// Every one the config has.
    All,
    /// The ones a language uses.
    InUse,
}

/// What the command line asks of `wend grammar`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Task {
    /// Builds the chosen grammars. A git grammar that is built is left alone unless `force` is given.
    Build { which: Which, force: bool },
    /// Says which grammars are built.
    List,
    /// Removes the grammars and the checkouts that the config doesn't name any more.
    Clean,
}

/// Runs `task` for the config in the user's folders, and returns what to print.
pub(crate) fn run(task: &Task) -> Result<String> {
    let (config, languages) = config::load_strict()?;
    let tool = Tool {
        config: &config,
        languages: &languages,
        cache: config::cache_directory().context("there is no cache folder")?,
        sources: config::sources_directory().context("there is no cache folder")?,
        base: config::config_directory(),
    };
    match task {
        Task::Build { which, force } => tool.build(which, *force),
        Task::List => Ok(tool.list()),
        Task::Clean => tool.clean(),
    }
}

/// Where a grammar that is built ends up in the cache, which is the mode and the folder.
pub(crate) struct Place {
    pub(crate) mode: Mode,
    /// The commit for a git grammar, and `local` for the others.
    pub(crate) folder: Box<str>,
}

/// Where the grammar `name` is cached, working out `use` and `rev` (passing `file` in `WEND_FILE`
/// when given).
pub(crate) fn place(name: &str, grammar: &Grammar, file: Option<&Path>) -> Result<Place> {
    valid_segment("grammar name", name)?;
    let mode = resolve::resolve(&grammar.mode, file).map_err(|reason| anyhow!("use: {reason}"))?;
    let folder = match mode {
        Mode::Git => {
            let git = grammar
                .git
                .as_ref()
                .with_context(|| no_table(name, "git"))?;
            let revision =
                resolve::resolve(&git.revision, file).map_err(|reason| anyhow!("rev: {reason}"))?;
            valid_segment("revision", &revision)?;
            revision
        }
        Mode::Source => {
            grammar
                .source
                .as_ref()
                .with_context(|| no_table(name, "source"))?;
            LOCAL_FOLDER.into()
        }
        Mode::Path => {
            grammar
                .path
                .as_ref()
                .with_context(|| no_table(name, "path"))?;
            LOCAL_FOLDER.into()
        }
    };
    Ok(Place { mode, folder })
}

/// The folder inside `cache` holding the built files of `name` at `folder`.
pub(crate) fn cache_directory(cache: &Path, name: &str, folder: &str) -> PathBuf {
    cache.join(name).join(folder)
}

struct Tool<'a> {
    config: &'a Config,
    languages: &'a Languages,
    /// The grammars that are built, the folder the editor reads.
    cache: PathBuf,
    /// The checkouts of git grammars.
    sources: PathBuf,
    /// The folder of the config file, which relative paths of a `path` grammar are relative to.
    base: Option<PathBuf>,
}

impl Tool<'_> {
    fn build(&self, which: &Which, force: bool) -> Result<String> {
        let names = self.with_dependencies(&self.chosen(which)?)?;
        if names.is_empty() {
            return Ok(
                "no language uses a grammar the config names, so nothing is built".to_owned(),
            );
        }
        let mut failed: Vec<&str> = vec![];
        for name in &names {
            let grammar = self
                .config
                .grammars
                .get(name)
                .context("a chosen grammar is in the config")?;
            let dependency = Self::place(name, grammar)
                .ok()
                .and_then(|place| failed_dependency(grammar, place.mode, &failed));
            let outcome = match dependency {
                Some(dependency) => {
                    Err(anyhow!("`{dependency}` could not be built, and it is used"))
                }
                None => self.build_one(name, grammar, force),
            };
            if let Err(error) = outcome {
                complain(&format!("{name}: {}", config::one_line(&error)));
                failed.push(name.as_str());
            }
        }
        if failed.is_empty() {
            Ok(String::new())
        } else {
            bail!("{} could not be built: {}", failed.len(), failed.join(", "))
        }
    }

    /// `names` with the grammars their highlights use put before them, each once, which is the
    /// order to build them in. There are no loops, since the config doesn't allow them.
    fn with_dependencies(&self, names: &[String]) -> Result<Vec<String>> {
        let mut ordered = vec![];
        for name in names {
            self.visit(name, &mut ordered)?;
        }
        Ok(ordered)
    }

    fn visit(&self, name: &str, ordered: &mut Vec<String>) -> Result<()> {
        if ordered.iter().any(|known| known == name) {
            return Ok(());
        }
        let grammar = self
            .config
            .grammars
            .get(name)
            .with_context(|| format!("the config has no grammar called `{name}`"))?;
        let place = Self::place(name, grammar)?;
        for part in grammar.highlights(place.mode).unwrap_or_default() {
            if let Part::Built(dependency) = part {
                self.visit(dependency, ordered)?;
            }
        }
        ordered.push(name.to_owned());
        Ok(())
    }

    /// The grammars to build.
    fn chosen(&self, which: &Which) -> Result<Vec<String>> {
        match which {
            Which::Named(names) => {
                let unknown = names
                    .iter()
                    .find(|name| self.config.grammars.get(name).is_none());
                if let Some(name) = unknown {
                    bail!("the config has no grammar called `{name}`");
                }
                Ok(names.iter().map(ToString::to_string).collect())
            }
            Which::All => Ok(self
                .config
                .grammars
                .iter()
                .map(|(name, _)| name.to_owned())
                .collect()),
            Which::InUse => Ok(self.in_use()),
        }
    }

    /// The grammars the languages use, each once, and a word on the languages that use one the
    /// config doesn't have.
    fn in_use(&self) -> Vec<String> {
        let mut used = vec![];
        for (language, name) in self.languages.grammar_names() {
            match name {
                Ok(name) if self.config.grammars.get(&name).is_some() => used.push(name),
                Ok(name) => complain(&format!(
                    "the language `{language}` uses `{name}`, which the config has no grammar for"
                )),
                Err(reason) => complain(&format!("the language `{language}`: grammar: {reason}")),
            }
        }
        used.sort();
        used.dedup();
        used
    }

    /// Where the grammar `name` is built to, working out the `use` and the commit if they are
    /// commands.
    fn place(name: &str, grammar: &Grammar) -> Result<Place> {
        place(name, grammar, None)
    }

    fn build_one(&self, name: &str, grammar: &Grammar, force: bool) -> Result<()> {
        let place = Self::place(name, grammar)?;
        let destination = cache_directory(&self.cache, name, &place.folder);
        let built = is_built(&destination, has_injections(grammar, place.mode));
        if place.mode == Mode::Git && !force && built {
            say(&format!("{name}: already built at {}", place.folder));
            return Ok(());
        }
        let artifacts = match place.mode {
            Mode::Git => {
                let git = grammar
                    .git
                    .as_ref()
                    .with_context(|| no_table(name, "git"))?;
                let url =
                    resolve::resolve(&git.url, None).map_err(|reason| anyhow!("url: {reason}"))?;
                let root = self.fetch(name, &url, &place.folder)?;
                self.produce(name, &root, &git.build)?
            }
            Mode::Source => {
                let source = grammar
                    .source
                    .as_ref()
                    .with_context(|| no_table(name, "source"))?;
                let directory = resolve::resolve(&source.directory, None)
                    .map_err(|reason| anyhow!("directory: {reason}"))?;
                let root = locate(None, &directory);
                self.produce(name, &root, &source.build)?
            }
            Mode::Path => {
                let files = grammar
                    .path
                    .as_ref()
                    .with_context(|| no_table(name, "path"))?;
                self.copy_files(files)?
            }
        };
        say(&format!("{name}: checking the grammar"));
        check(name, &artifacts)?;
        install(&destination, &artifacts)?;
        say(&format!("{name}: built into {}", destination.display()));
        Ok(())
    }

    /// Runs the build of `build` in `root` if it has one, and reads the wasm and the queries it
    /// leaves there, each joined in the order listed.
    fn produce(&self, name: &str, root: &Path, build: &Build) -> Result<Artifacts> {
        if let Some(command) = &build.command {
            say(&format!("{name}: building in {}", root.display()));
            let status = Command::new("sh")
                .args(["-c", command])
                .current_dir(root)
                .env("WEND_GRAMMAR", name)
                .status()
                .context("cannot run sh")?;
            if !status.success() {
                bail!("the build command ended with {status}");
            }
        }
        let wasm =
            resolve::resolve(&build.wasm, None).map_err(|reason| anyhow!("wasm: {reason}"))?;
        let wasm = read(&locate(Some(root), &wasm))?;
        Ok(Artifacts {
            wasm: wasm.into(),
            highlights: self.join(Some(root), &build.highlights)?.into(),
            injections: join_files(Some(root), &build.injections)?.into(),
        })
    }

    /// Reads the wasm and the queries of files that are built, relative to the config folder.
    fn copy_files(&self, files: &Files) -> Result<Artifacts> {
        let base = self.base.as_deref();
        let wasm =
            resolve::resolve(&files.wasm, None).map_err(|reason| anyhow!("wasm: {reason}"))?;
        let wasm = read(&locate(base, &wasm))?;
        Ok(Artifacts {
            wasm: wasm.into(),
            highlights: self.join(base, &files.highlights)?.into(),
            injections: join_files(base, &files.injections)?.into(),
        })
    }

    /// The parts of the highlights one after another, a line break after each: a file is read
    /// from where `base` says, and the highlights of another grammar from the cache, where its
    /// build put them.
    fn join(&self, base: Option<&Path>, parts: &[Part]) -> Result<Vec<u8>> {
        let mut joined = vec![];
        for part in parts {
            let text = match part {
                Part::File(file) => read(&locate(base, file))?,
                Part::Built(name) => self.built_highlights(name)?,
            };
            joined.extend_from_slice(&text);
            joined.push(b'\n');
        }
        Ok(joined)
    }

    /// The highlights of the grammar `name` as its build left them in the cache.
    fn built_highlights(&self, name: &str) -> Result<Vec<u8>> {
        let grammar = self
            .config
            .grammars
            .get(name)
            .with_context(|| format!("the config has no grammar called `{name}`"))?;
        let place = Self::place(name, grammar)?;
        let file = cache_directory(&self.cache, name, &place.folder).join(HIGHLIGHTS_FILE);
        fs::read(&file).with_context(|| {
            format!("the grammar `{name}` is not built, so its highlights can't be used")
        })
    }

    /// The checkout of `url` at `revision`, fetched when it isn't there.
    fn fetch(&self, name: &str, url: &str, revision: &str) -> Result<PathBuf> {
        valid_segment("grammar name", name)?;
        valid_segment("revision", revision)?;
        let root = self.sources.join(name).join(revision);
        if root.join(".git").exists()
            && git_output(&root, &["rev-parse", "HEAD"]).ok().as_deref() == Some(revision)
        {
            return Ok(root);
        }
        say(&format!("{name}: fetching {url} at {revision}"));
        remove(&root)?;
        fs::create_dir_all(&root).with_context(|| format!("cannot make {}", root.display()))?;
        // One commit is much less than the history, and GitHub and most hosts serve it by hash
        let shallow = git(&root, &["init", "--quiet"])
            .and_then(|()| git(&root, &["remote", "add", "origin", url]))
            .and_then(|()| {
                git(
                    &root,
                    &["fetch", "--quiet", "--depth", "1", "origin", revision],
                )
            })
            .and_then(|()| git(&root, &["checkout", "--quiet", "FETCH_HEAD"]));
        if shallow.is_err() {
            remove(&root)?;
            let parent = root.parent().context("a checkout has a folder")?;
            git(parent, &["clone", "--quiet", url, &root.to_string_lossy()])?;
            git(&root, &["checkout", "--quiet", revision])?;
        }
        Ok(root)
    }

    fn list(&self) -> String {
        let mut lines = vec![];
        for (name, grammar) in self.config.grammars.iter() {
            let line = match Self::place(name, grammar) {
                Ok(place) => {
                    let built = is_built(
                        &cache_directory(&self.cache, name, &place.folder),
                        has_injections(grammar, place.mode),
                    );
                    let mode = match place.mode {
                        Mode::Git => "git",
                        Mode::Source => "source",
                        Mode::Path => "path",
                    };
                    let revision: String = place.folder.chars().take(10).collect();
                    format!(
                        "{name}  {mode}  {revision}  {}",
                        if built { "built" } else { "missing" }
                    )
                }
                Err(error) => format!("{name}  {}", config::one_line(&error)),
            };
            lines.push(line);
        }
        lines.join("\n")
    }

    fn clean(&self) -> Result<String> {
        let mut kept: Vec<(String, String)> = vec![];
        // The grammars whose place can't be worked out, which may be built where it can, so
        // nothing of theirs is removed
        let mut unsure: Vec<&str> = vec![];
        for (name, grammar) in self.config.grammars.iter() {
            match Self::place(name, grammar) {
                Ok(place) => kept.push((name.to_owned(), place.folder.into())),
                Err(error) => {
                    complain(&format!(
                        "{name}: {}, so what is built of it is kept",
                        config::one_line(&error)
                    ));
                    unsure.push(name);
                }
            }
        }
        let mut removed = vec![];
        for base in [&self.cache, &self.sources] {
            let stale = folders(base)
                .into_iter()
                .filter(|pair| !kept.contains(pair) && !unsure.contains(&pair.0.as_str()));
            for (name, folder) in stale {
                let path = base.join(&name).join(&folder);
                remove(&path)?;
                // The folder of the grammar goes too once nothing is left in it, and stays when
                // something is
                drop(fs::remove_dir(base.join(&name)));
                removed.push(path.display().to_string());
            }
        }
        if removed.is_empty() {
            Ok("nothing to remove".to_owned())
        } else {
            Ok(format!("removed {}", removed.join("\n        ")))
        }
    }
}

/// The grammar of those in `failed` that `grammar`'s highlights use, if there is one.
fn failed_dependency<'a>(grammar: &Grammar, mode: Mode, failed: &[&'a str]) -> Option<&'a str> {
    grammar
        .highlights(mode)?
        .iter()
        .find_map(|part| match part {
            Part::Built(name) => failed.iter().copied().find(|known| *known == &**name),
            Part::File(_) => None,
        })
}

fn valid_segment(kind: &str, value: &str) -> Result<()> {
    let mut parts = Path::new(value).components();
    let is_single_normal = matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    );
    if !is_single_normal || value.contains(['/', '\\', '\0']) {
        bail!("invalid {kind} `{value}`: must be a single folder name");
    }
    Ok(())
}

fn no_table(name: &str, mode: &str) -> String {
    format!("the grammar `{name}` has no `{mode}` table")
}

/// Whether `directory` holds a grammar that was built, with the injections file that every build
/// since they exist writes, even an empty one, so that an older build is built again. A grammar
/// that names injections in the config has them in it: a build from before the config said so
/// left the file empty.
fn is_built(directory: &Path, has_injections: bool) -> bool {
    let files = [WASM_FILE, HIGHLIGHTS_FILE, INJECTIONS_FILE];
    let injections = directory.join(INJECTIONS_FILE);
    files.iter().all(|file| directory.join(file).is_file())
        && (!has_injections || fs::metadata(injections).is_ok_and(|file| file.len() > 0))
}

/// Whether the table of `grammar` for `mode` names files of injections.
fn has_injections(grammar: &Grammar, mode: Mode) -> bool {
    grammar
        .injections(mode)
        .is_some_and(|files| !files.is_empty())
}

/// What a build leaves: the compiled grammar and the text of each of its queries.
struct Artifacts {
    wasm: Box<[u8]>,
    highlights: Box<[u8]>,
    /// Empty for a grammar with no injections.
    injections: Box<[u8]>,
}

/// The files of a query one after another, a line break after each, read from where `base` says.
fn join_files(base: Option<&Path>, files: &[Box<str>]) -> Result<Vec<u8>> {
    let mut joined = vec![];
    for file in files {
        joined.extend_from_slice(&read(&locate(base, file))?);
        joined.push(b'\n');
    }
    Ok(joined)
}

fn read(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).with_context(|| format!("cannot read {}", path.display()))
}

/// `path` as a place on the disk: `~/` is the home folder, and a path that isn't absolute is
/// inside `base` when there is one.
fn locate(base: Option<&Path>, path: &str) -> PathBuf {
    let path = match (path.strip_prefix("~/"), env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest),
        _ => PathBuf::from(path),
    };
    match base {
        Some(base) if path.is_relative() => base.join(path),
        _ => path,
    }
}

/// Tries the grammar: the wasm has to load, and the queries have to compile against it.
fn check(name: &str, artifacts: &Artifacts) -> Result<()> {
    let mut loader = Loader::new().context("cannot start the tree-sitter loader")?;
    loader
        .load(
            LanguageTag::new(name),
            &artifacts.wasm,
            &artifacts.highlights,
            &artifacts.injections,
            &[],
        )
        .map(drop)
        .context("the grammar does not load, so it is not put in the cache")
}

/// Puts the grammar in `destination` in one step: written beside it first, then moved into
/// place, so a failure never leaves a half built grammar for the editor to find.
fn install(destination: &Path, artifacts: &Artifacts) -> Result<()> {
    let parent = destination.parent().context("a grammar has a folder")?;
    fs::create_dir_all(parent).with_context(|| format!("cannot make {}", parent.display()))?;
    let temporary = parent.join(format!(".building-{}", process::id()));
    remove(&temporary)?;
    fs::create_dir_all(&temporary)?;
    fs::write(temporary.join(WASM_FILE), &artifacts.wasm)?;
    fs::write(temporary.join(HIGHLIGHTS_FILE), &artifacts.highlights)?;
    fs::write(temporary.join(INJECTIONS_FILE), &artifacts.injections)?;
    remove(destination)?;
    fs::rename(&temporary, destination)
        .with_context(|| format!("cannot move the grammar to {}", destination.display()))
}

/// Removes `path` and what is in it, when there is anything.
fn remove(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("cannot remove {}", path.display())),
    }
}

/// The `name/folder` pairs under `base`, without the ones a build is still writing.
fn folders(base: &Path) -> Vec<(String, String)> {
    let mut found = vec![];
    let Ok(names) = fs::read_dir(base) else {
        return found;
    };
    for name in names.flatten() {
        let Ok(inner) = fs::read_dir(name.path()) else {
            continue;
        };
        for folder in inner.flatten() {
            let folder_name = folder.file_name().to_string_lossy().into_owned();
            if !folder_name.starts_with('.') {
                found.push((name.file_name().to_string_lossy().into_owned(), folder_name));
            }
        }
    }
    found
}

/// Runs `git` with `args` in `directory`, and says what it complained about when it fails.
fn git(directory: &Path, args: &[&str]) -> Result<()> {
    git_output(directory, args).map(drop)
}

fn git_output(directory: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .output()
        .context("cannot run git")?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The Rust grammar of the tests, read from the cache `just grammars` fills.
#[cfg(test)]
#[path = "../../wend-core/tests/support/grammar.rs"]
mod test_grammar;

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder of the test's own, which is removed when it ends.
    struct Folder(PathBuf);

    impl Folder {
        fn new(test: &str) -> Self {
            let path = env::temp_dir().join(format!("wend-tool-{test}-{}", process::id()));
            drop(fs::remove_dir_all(&path));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    /// A config and what a tool for it needs, working in the folders of `home`.
    struct Fixture {
        config: Config,
        languages: Languages,
        cache: PathBuf,
        sources: PathBuf,
        base: PathBuf,
    }

    impl Fixture {
        fn new(text: &str, home: &Folder) -> Self {
            let config = Config::parse(text).unwrap();
            let languages = Languages::new(text, config.grammars.clone(), None).unwrap();
            Self {
                config,
                languages,
                cache: home.path("cache"),
                sources: home.path("sources"),
                base: home.path("config"),
            }
        }

        fn tool(&self) -> Tool<'_> {
            Tool {
                config: &self.config,
                languages: &self.languages,
                cache: self.cache.clone(),
                sources: self.sources.clone(),
                base: Some(self.base.clone()),
            }
        }
    }

    fn built(
        text: &str,
        home: &Folder,
        run: impl FnOnce(&Tool<'_>) -> Result<String>,
    ) -> Result<String> {
        run(&Fixture::new(text, home).tool())
    }

    /// A folder with the Rust grammar's wasm in it, to build from.
    fn folder_with_wasm(home: &Folder, highlights: &str) -> PathBuf {
        let (wasm, _) = test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let folder = home.path("rust-source");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("rust.wasm"), wasm).unwrap();
        fs::write(folder.join("h.scm"), highlights).unwrap();
        folder
    }

    fn source_config(folder: &Path, build: &str) -> String {
        format!(
            "[grammars.rust]\nuse = \"source\"\n[grammars.rust.source]\ndirectory = \"{}\"\n\
             build = \"{build}\"\nwasm = \"out.wasm\"\nhighlights = \"h.scm\"\n",
            folder.display()
        )
    }

    fn build_all(tool: &Tool<'_>) -> Result<String> {
        tool.build(&Which::Named(Box::new(["rust".into()])), false)
    }

    #[test]
    fn a_folder_is_built_checked_and_put_in_the_cache() {
        let home = Folder::new("folder");
        let folder = folder_with_wasm(&home, "(identifier) @variable");
        let config = source_config(&folder, "cp rust.wasm out.wasm");

        built(&config, &home, build_all).unwrap();

        let done = home.path("cache/rust/local");
        assert!(
            fs::read(done.join("grammar.wasm"))
                .unwrap()
                .starts_with(b"\0asm")
        );
        assert_eq!(
            fs::read(done.join("highlights.scm")).unwrap(),
            b"(identifier) @variable\n"
        );
    }

    #[test]
    fn the_injections_of_a_grammar_are_joined_and_put_in_the_cache_with_it() {
        let home = Folder::new("injections");
        let folder = folder_with_wasm(&home, "(identifier) @variable");
        fs::write(
            folder.join("i.scm"),
            "((string_content) @injection.content (#set! injection.language \"x\"))",
        )
        .unwrap();
        let config = format!(
            "{}injections = [\"i.scm\", \"i.scm\"]\n",
            source_config(&folder, "cp rust.wasm out.wasm")
        );

        built(&config, &home, build_all).unwrap();

        let injections = fs::read(home.path("cache/rust/local/injections.scm")).unwrap();
        let query = "((string_content) @injection.content (#set! injection.language \"x\"))";
        assert_eq!(
            String::from_utf8(injections).unwrap(),
            format!("{query}\n{query}\n"),
            "the files are joined in the order listed, a line break after each"
        );
    }

    #[test]
    fn a_grammar_with_no_injections_has_an_empty_file_of_them() {
        let home = Folder::new("no-injections");
        let folder = folder_with_wasm(&home, "(identifier) @variable");
        let config = source_config(&folder, "cp rust.wasm out.wasm");

        built(&config, &home, build_all).unwrap();

        let done = home.path("cache/rust/local");
        assert_eq!(fs::read(done.join("injections.scm")).unwrap(), b"");
        assert!(is_built(&done, false), "nothing is missing");
        assert!(
            !is_built(&done, true),
            "but the config says it has injections, so a build that left none is out of date"
        );
    }

    #[test]
    fn an_injections_query_that_names_no_content_is_an_error_that_leaves_the_cache_alone() {
        let home = Folder::new("bad-injections");
        let folder = folder_with_wasm(&home, "(identifier) @variable");
        fs::write(folder.join("i.scm"), "(string_content) @other").unwrap();
        let config = format!(
            "{}injections = \"i.scm\"\n",
            source_config(&folder, "cp rust.wasm out.wasm")
        );

        let result = built(&config, &home, build_all);

        assert!(result.is_err(), "it finds nothing to parse");
        assert!(!home.path("cache/rust/local").exists());
    }

    #[test]
    fn a_query_that_does_not_fit_the_grammar_is_an_error_that_leaves_the_cache_alone() {
        let home = Folder::new("bad-query");
        let folder = folder_with_wasm(&home, "(no_such_node) @variable");
        let config = source_config(&folder, "cp rust.wasm out.wasm");
        let old = home.path("cache/rust/local");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("grammar.wasm"), b"old").unwrap();
        fs::write(old.join("highlights.scm"), b"old").unwrap();

        let result = built(&config, &home, build_all);

        assert!(result.is_err(), "the query doesn't fit");
        assert_eq!(
            fs::read(old.join("grammar.wasm")).unwrap(),
            b"old",
            "what was there stays"
        );
    }

    #[test]
    fn a_build_command_that_fails_stops_the_build() {
        let home = Folder::new("failing");
        let folder = folder_with_wasm(&home, "(identifier) @variable");
        let config = source_config(&folder, "exit 3");

        let error = built(&config, &home, build_all).unwrap_err().to_string();

        assert!(error.contains("1 could not be built"), "{error}");
        assert!(!home.path("cache/rust/local").exists());
    }

    #[test]
    fn files_that_are_built_are_copied_from_next_to_the_config() {
        let home = Folder::new("path");
        let (wasm, _) = test_grammar::rust_grammar().expect("the grammar of the tests is built");
        fs::create_dir_all(home.path("config")).unwrap();
        fs::write(home.path("config/mine.wasm"), wasm).unwrap();
        fs::write(home.path("config/mine.scm"), "(identifier) @variable").unwrap();
        let config = "[grammars.rust]\nuse = \"path\"\n[grammars.rust.path]\nwasm = \"mine.wasm\"\nhighlights = [\"mine.scm\", \"mine.scm\"]\n";

        built(config, &home, build_all).unwrap();

        assert_eq!(
            fs::read(home.path("cache/rust/local/highlights.scm")).unwrap(),
            b"(identifier) @variable\n(identifier) @variable\n",
            "the files are joined in the order listed"
        );
    }

    /// A git repository with the Rust wasm and a query committed, and its commit.
    fn repository(home: &Folder) -> (PathBuf, String) {
        let (wasm, _) = test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let repository = home.path("repository");
        fs::create_dir_all(&repository).unwrap();
        fs::write(repository.join("rust.wasm"), wasm).unwrap();
        fs::write(repository.join("queries.scm"), "(identifier) @variable").unwrap();
        git(&repository, &["init", "--quiet"]).unwrap();
        git(&repository, &["add", "."]).unwrap();
        git(
            &repository,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "--quiet",
                "-m",
                "grammar",
            ],
        )
        .unwrap();
        let commit = git_output(&repository, &["rev-parse", "HEAD"]).unwrap();
        (repository, commit)
    }

    #[test]
    fn a_git_grammar_is_fetched_at_its_commit_and_not_built_again_until_forced() {
        let home = Folder::new("git");
        let (repository, commit) = repository(&home);
        let config = format!(
            "[grammars.rust.git]\nurl = \"file://{}\"\nrev = \"{commit}\"\nbuild = \"\"\nwasm = \"rust.wasm\"\nhighlights = \"queries.scm\"\n",
            repository.display()
        );

        built(&config, &home, build_all).unwrap();

        let done = home.path(&format!("cache/rust/{commit}"));
        assert!(is_built(&done, false), "it is under the commit");
        assert!(
            home.path(&format!("sources/rust/{commit}/rust.wasm"))
                .exists()
        );

        // The repository is gone, so a second build that fetched again would fail
        fs::remove_dir_all(&repository).unwrap();
        built(&config, &home, build_all).unwrap();
        let forced = built(&config, &home, |tool| {
            tool.build(&Which::Named(Box::new(["rust".into()])), true)
        });
        assert!(
            forced.is_ok(),
            "the checkout is kept, so even a forced build needs no fetch"
        );
    }

    /// Two grammars built from folders, the second using the highlights of the first.
    fn pair(home: &Folder, base_query: &str, derived_query: &str) -> String {
        let (wasm, _) = test_grammar::rust_grammar().expect("the grammar of the tests is built");
        for (name, query) in [("base", base_query), ("derived", derived_query)] {
            let folder = home.path(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("rust.wasm"), &wasm).unwrap();
            fs::write(folder.join("h.scm"), query).unwrap();
        }
        let table = |name: &str, highlights: &str| {
            format!(
                "[grammars.{name}.source]\ndirectory = \"{}\"\nbuild = \"cp rust.wasm out.wasm\"\nwasm = \"out.wasm\"\nhighlights = {highlights}\n",
                home.path(name).display()
            )
        };
        format!(
            "{}{}",
            table("base", "\"h.scm\""),
            table("derived", "[\"base:highlights\", \"h.scm\"]")
        )
    }

    #[test]
    fn a_grammar_that_uses_the_highlights_of_another_is_built_after_it_and_joins_them() {
        let home = Folder::new("derived");
        let config = pair(&home, "(identifier) @variable", "(string_literal) @string");
        let fixture = Fixture::new(&config, &home);

        fixture
            .tool()
            .build(&Which::Named(Box::new(["derived".into()])), false)
            .unwrap();

        let derived = fs::read(home.path("cache/derived/local/highlights.scm")).unwrap();
        assert_eq!(
            String::from_utf8(derived).unwrap(),
            "(identifier) @variable\n\n(string_literal) @string\n",
            "the other grammar's highlights, then its own"
        );
        assert!(
            is_built(&home.path("cache/base/local"), false),
            "base was built first, though only derived was named"
        );
    }

    #[test]
    fn the_dependencies_come_before_the_grammars_that_use_them() {
        let home = Folder::new("order");
        let config = pair(&home, "(identifier) @variable", "(string_literal) @string");
        let fixture = Fixture::new(&config, &home);

        let order = fixture
            .tool()
            .with_dependencies(&["derived".to_owned(), "base".to_owned()])
            .unwrap();

        assert_eq!(order, ["base", "derived"], "each once, base first");
    }

    #[test]
    fn a_grammar_whose_dependency_failed_is_not_built() {
        let home = Folder::new("failed-dependency");
        let config = pair(
            &home,
            "(no_such_node) @variable",
            "(string_literal) @string",
        );
        let fixture = Fixture::new(&config, &home);

        let error = fixture
            .tool()
            .build(&Which::Named(Box::new(["derived".into()])), false)
            .unwrap_err()
            .to_string();

        assert!(error.contains("2 could not be built"), "{error}");
        assert!(
            !is_built(&home.path("cache/derived/local"), false),
            "nothing is built on a failure"
        );
    }

    #[test]
    fn list_says_which_grammars_are_built() {
        let home = Folder::new("list");
        let folder = folder_with_wasm(&home, "(identifier) @variable");
        let config = source_config(&folder, "cp rust.wasm out.wasm");

        let before = built(&config, &home, |tool| Ok(tool.list())).unwrap();
        built(&config, &home, build_all).unwrap();
        let after = built(&config, &home, |tool| Ok(tool.list())).unwrap();

        assert!(before.contains("rust  source  local  missing"), "{before}");
        assert!(after.contains("rust  source  local  built"), "{after}");
    }

    #[test]
    fn clean_removes_what_the_config_no_longer_names_and_keeps_the_rest() {
        let home = Folder::new("clean");
        let config = "[grammars.rust.git]\nurl = \"u\"\nrev = \"keep\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";
        for stale in [
            "cache/rust/keep",
            "cache/rust/older",
            "cache/gone/local",
            "sources/rust/keep",
            "sources/rust/older",
        ] {
            fs::create_dir_all(home.path(stale)).unwrap();
        }

        let said = Fixture::new(config, &home).tool().clean().unwrap();

        assert!(home.path("cache/rust/keep").exists());
        assert!(home.path("sources/rust/keep").exists());
        assert!(!home.path("cache/rust/older").exists());
        assert!(!home.path("cache/gone").exists(), "nothing is left of it");
        assert!(!home.path("sources/rust/older").exists());
        assert!(said.contains("removed"), "{said}");
    }

    #[test]
    fn clean_keeps_what_is_built_of_a_grammar_whose_place_cannot_be_worked_out() {
        let home = Folder::new("clean-unsure");
        let config = "[grammars.rust.git]\nurl = \"u\"\nrev = { command = \"exit 1\" }\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";
        fs::create_dir_all(home.path("cache/rust/abc")).unwrap();
        fs::create_dir_all(home.path("cache/gone/local")).unwrap();

        Fixture::new(config, &home).tool().clean().unwrap();

        assert!(
            home.path("cache/rust/abc").exists(),
            "the commit couldn't be told, so it may be this one"
        );
        assert!(
            !home.path("cache/gone").exists(),
            "and what the config lacks still goes"
        );
    }

    #[test]
    fn what_to_build_is_what_the_languages_use_unless_names_or_all_are_given() {
        let home = Folder::new("chosen");
        let text = "[grammars.extra.path]\nwasm = \"a\"\nhighlights = \"b\"\n";
        let fixture = Fixture::new(text, &home);
        let tool = fixture.tool();

        let in_use = tool.chosen(&Which::InUse).unwrap();
        let all = tool.chosen(&Which::All).unwrap();

        assert!(
            in_use.contains(&"rust".to_owned()),
            "the language rust uses it"
        );
        assert!(
            !in_use.contains(&"extra".to_owned()),
            "no language uses extra"
        );
        assert!(all.contains(&"extra".to_owned()), "all of them have it");
        assert!(
            in_use.iter().all(|name| all.contains(name)),
            "all of them has what the languages use"
        );
        assert!(
            all.contains(&"ecma".to_owned()) && !in_use.contains(&"ecma".to_owned()),
            "ecma only carries highlights for others, so no language uses it"
        );
        assert_eq!(
            tool.chosen(&Which::Named(Box::new(["extra".into()])))
                .unwrap(),
            ["extra"]
        );
        assert!(
            tool.chosen(&Which::Named(Box::new(["nope".into()])))
                .is_err()
        );
    }

    #[test]
    fn path_traversal_in_grammar_name_or_revision_is_rejected() {
        let home = Folder::new("traversal");
        let bad_rev = "[grammars.rust.git]\nurl = \"u\"\nrev = \"../escape\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";
        let fixture = Fixture::new(bad_rev, &home);
        let grammar = fixture.config.grammars.get("rust").unwrap();
        assert!(
            Tool::place("rust", grammar).is_err(),
            "a revision with `..` must be rejected"
        );

        let abs_rev = "[grammars.rust.git]\nurl = \"u\"\nrev = \"/tmp/escape\"\nbuild = \"make\"\nwasm = \"x.wasm\"\nhighlights = \"h.scm\"\n";
        let fixture = Fixture::new(abs_rev, &home);
        let grammar = fixture.config.grammars.get("rust").unwrap();
        assert!(
            Tool::place("rust", grammar).is_err(),
            "an absolute revision must be rejected"
        );

        let ok = "[grammars.extra.path]\nwasm = \"a\"\nhighlights = \"b\"\n";
        let fixture = Fixture::new(ok, &home);
        let grammar = fixture.config.grammars.get("extra").unwrap();
        assert!(
            Tool::place("../escape", grammar).is_err(),
            "a grammar name with `..` must be rejected"
        );
    }

    #[test]
    fn fetch_recovers_from_an_empty_git_directory() {
        let home = Folder::new("partial-git");
        let upstream = home.path("upstream");
        fs::create_dir_all(&upstream).unwrap();
        git(&upstream, &["init", "--quiet"]).unwrap();
        git(&upstream, &["config", "user.email", "test@example.com"]).unwrap();
        git(&upstream, &["config", "user.name", "Test"]).unwrap();
        fs::write(upstream.join("file.txt"), "ok").unwrap();
        git(&upstream, &["add", "file.txt"]).unwrap();
        git(&upstream, &["commit", "--quiet", "-m", "init"]).unwrap();
        let revision = git_output(&upstream, &["rev-parse", "HEAD"]).unwrap();

        // Simulate an interrupted fetch that ran `git init` and died before creating HEAD
        let broken = home.path(&format!("sources/rust/{revision}"));
        fs::create_dir_all(&broken).unwrap();
        git(&broken, &["init", "--quiet"]).unwrap();

        let fixture = Fixture::new("", &home);
        let root = fixture
            .tool()
            .fetch("rust", upstream.to_str().unwrap(), &revision)
            .unwrap();

        assert_eq!(fs::read_to_string(root.join("file.txt")).unwrap(), "ok");
    }
}
