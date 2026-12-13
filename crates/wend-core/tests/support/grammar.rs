//! The grammars the tests and the benches highlight with, Rust and the two of Markdown. They are
//! not in the repository: they are read from the cache wend builds grammars into,
//! `wend/grammars/<name>/<rev>/` under `$XDG_CACHE_HOME` or `~/.cache`, at the commit
//! `config/default.toml` pins. `just grammars` builds them there, and the recipes that run tests
//! and benches call it first.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use wend_core::config::{Config, Resolvable};

/// The compiled grammar of Rust and the source of its highlights query, or why they can't be
/// read.
pub(crate) fn rust_grammar() -> Result<(Vec<u8>, Vec<u8>), String> {
    grammar("rust")
}

/// The source of the injections query of the grammar `name`, empty for a grammar with none, or why
/// it can't be read.
#[allow(
    dead_code,
    reason = "only the integration tests read injections, and this file is shared with the benches"
)]
pub(crate) fn injections(name: &str) -> Result<Vec<u8>, String> {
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
pub(crate) fn grammar(name: &str) -> Result<(Vec<u8>, Vec<u8>), String> {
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

/// Where the cache holds the grammar `name`, at the commit the default config pins.
fn directory(name: &str) -> Result<PathBuf, String> {
    let Some(Resolvable::Fixed(revision)) = Config::default()
        .grammars
        .get(name)
        .and_then(|grammar| grammar.git.as_ref())
        .map(|git| git.revision.clone())
    else {
        return Err(format!(
            "the default config names no git grammar called {name}"
        ));
    };
    let cache = env::var_os("XDG_CACHE_HOME")
        .filter(|directory| !directory.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
        .ok_or("there is no cache folder")?;
    Ok(cache.join("wend/grammars").join(name).join(&*revision))
}
