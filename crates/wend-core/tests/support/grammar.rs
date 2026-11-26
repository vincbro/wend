//! The Rust grammar the tests and the benches highlight with. It is not in the repository: it is
//! read from the cache wend builds grammars into, `wend/grammars/rust/<rev>/` under
//! `$XDG_CACHE_HOME` or `~/.cache`, at the commit `config/default.toml` pins. `just grammars`
//! builds it there, and the recipes that run tests and benches call it first.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use wend_core::config::{Config, Resolvable};

/// The compiled grammar and the source of its highlights query, or why they can't be read.
pub(crate) fn rust_grammar() -> Result<(Vec<u8>, Vec<u8>), String> {
    let Some(Resolvable::Fixed(revision)) = Config::default()
        .grammars
        .get("rust")
        .and_then(|grammar| grammar.git.as_ref())
        .map(|git| git.revision.clone())
    else {
        return Err("the default config names no git grammar called rust".to_owned());
    };
    let cache = env::var_os("XDG_CACHE_HOME")
        .filter(|directory| !directory.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".cache")))
        .ok_or("there is no cache folder")?;
    let directory = cache.join("wend/grammars/rust").join(&revision);
    let read = |name: &str| {
        let path = directory.join(name);
        fs::read(&path).map_err(|error| {
            format!(
                "the Rust grammar of the tests isn't built, run `just grammars` ({}: {error})",
                path.display()
            )
        })
    };
    Ok((read("grammar.wasm")?, read("highlights.scm")?))
}
