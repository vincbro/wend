//! The grammars the tests and the benches highlight with, Rust and the two of Markdown. They are
//! not in the repository: they are read from the cache wend builds grammars into,
//! `wend/grammars/<name>/<rev>/` under `$XDG_CACHE_HOME` or `~/.cache`, at the commit
//! `config/default.toml` pins. `just grammars` builds them there, and the recipes that run tests
//! and benches call it first.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use toml_edit::DocumentMut;

/// The config wend ships, for the commits it pins the grammars at.
const DEFAULT_CONFIG: &str = include_str!("../../../../config/default.toml");

/// The compiled grammar of Rust and the source of its highlights query, or why they can't be
/// read.
pub fn rust_grammar() -> Result<(Vec<u8>, Vec<u8>), String> {
    grammar("rust")
}

/// The source of the injections query of the grammar `name`, empty for a grammar with none, or why
/// it can't be read.
pub fn injections(name: &str) -> Result<Vec<u8>, String> {
    let directory = directory(name)?;
    let path = directory.join("injections.scm");
    fs::read(&path).map_err(|error| {
        format!(
            "the {name} grammar of the tests has no injections, run `just grammars` ({}: {error})",
            path.display()
        )
    })
}

/// The compiled grammar `name` and the source of its highlights query, or why they can't be
/// read.
pub fn grammar(name: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
    let directory = directory(name)?;
    let read = |file: &str| {
        let path = directory.join(file);
        fs::read(&path).map_err(|error| {
            format!(
                "the {name} grammar of the tests isn't built, run `just grammars` ({}: {error})",
                path.display()
            )
        })
    };
    Ok((read("grammar.wasm")?, read("highlights.scm")?))
}

/// The commit the default config pins the grammar `name` at, which a grammar that inherits from
/// another can leave to that one, as the two of Markdown do.
fn revision(name: &str) -> Option<String> {
    let config: DocumentMut = DEFAULT_CONFIG.parse().ok()?;
    let grammars = config.get("grammars")?;
    let mut entry = grammars.get(name)?;
    loop {
        if let Some(revision) = entry.get("git").and_then(|git| git.get("rev")) {
            return revision.as_str().map(str::to_owned);
        }
        entry = grammars.get(entry.get("inherits")?.as_str()?)?;
    }
}

/// Where the cache holds the grammar `name`, at the commit the default config pins.
fn directory(name: &str) -> Result<PathBuf, String> {
    let Some(revision) = revision(name) else {
        return Err(format!(
            "the default config names no git grammar called {name}"
        ));
    };
    let cache = env::var_os("XDG_CACHE_HOME")
        .filter(|directory| !directory.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
        .ok_or("there is no cache folder")?;
    Ok(cache.join("wend/grammars").join(name).join(revision))
}
