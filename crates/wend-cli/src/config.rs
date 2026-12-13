//! Finds and reads the config file and the theme files, which the core never does itself.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use wend_core::config::Config;
pub(crate) use wend_core::config::DEFAULT;

use crate::language::Languages;

pub(crate) mod theme;

/// An environment variable that names an absolute folder. A relative path would be resolved
/// against the current directory, where an untrusted project could place files of its own.
fn absolute_env(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|directory| directory.is_absolute())
}

/// Where the config lives: `$XDG_CONFIG_HOME/wend/config.toml`, or under `~/.config`.
fn config_path() -> Option<PathBuf> {
    let directory =
        absolute_env("XDG_CONFIG_HOME").or_else(|| Some(absolute_env("HOME")?.join(".config")))?;
    Some(directory.join("wend").join("config.toml"))
}

/// The folder wend keeps what it makes in: `$XDG_CACHE_HOME/wend`, or under `~/.cache`.
fn cache_root() -> Option<PathBuf> {
    let directory =
        absolute_env("XDG_CACHE_HOME").or_else(|| Some(absolute_env("HOME")?.join(".cache")))?;
    Some(directory.join("wend"))
}

/// The file the trusted folders are saved in: `$XDG_DATA_HOME/wend/trusted`, or under
/// `~/.local/share`. Not the cache, which is for what can be made again.
pub(crate) fn trust_file() -> Option<Box<Path>> {
    let directory = absolute_env("XDG_DATA_HOME")
        .or_else(|| Some(absolute_env("HOME")?.join(".local/share")))?;
    Some(directory.join("wend").join("trusted").into())
}

/// Where wend keeps the grammars it builds, which the editor reads.
pub(crate) fn cache_directory() -> Option<PathBuf> {
    Some(cache_root()?.join("grammars"))
}

/// Where wend keeps the checkouts it builds grammars from, so a rebuild fetches nothing.
pub(crate) fn sources_directory() -> Option<PathBuf> {
    Some(cache_root()?.join("sources"))
}

/// The folder of the config file, which a relative path in it is relative to.
pub(crate) fn config_directory() -> Option<PathBuf> {
    config_path()?.parent().map(Path::to_path_buf)
}

/// Reads the config file the way `load` does, but a file that is wrong is an error: a tool that
/// builds what the config says has no business guessing what it meant.
pub(crate) fn load_strict() -> Result<(Config, Languages)> {
    match config_path() {
        Some(path) => load_from(&path),
        None => Ok((Config::default(), default_languages())),
    }
}

/// The text of the config file, none when there is no file.
fn read(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("failed to read {}", path.display())),
    }
}

/// What reading the config file gave.
pub(crate) struct Loaded {
    pub(crate) config: Config,
    /// What the `[languages]` tables say that the core doesn't read.
    pub(crate) languages: Languages,
    /// What was wrong with the file, when the defaults are used in its place.
    pub(crate) problem: Option<String>,
}

/// Reads the config file. With no file the default config is used. A file that doesn't parse
/// is no reason to end: the default config is used, and the problem is returned to be shown.
pub(crate) fn load() -> Loaded {
    let loaded = match config_path() {
        Some(path) => load_from(&path),
        None => Ok((Config::default(), default_languages())),
    };
    match loaded {
        Ok((config, languages)) => Loaded {
            config,
            languages,
            problem: None,
        },
        Err(error) => Loaded {
            config: Config::default(),
            languages: default_languages(),
            problem: Some(format!("{}, using the default config", one_line(&error))),
        },
    }
}

/// Reads the config file and the theme it names the way `load` does, but says what is wrong
/// with them as an error. Returns what was read, for a person to see.
pub(crate) fn check() -> Result<String> {
    let (config, source) = match config_path() {
        Some(path) => match read(&path)? {
            Some(text) => {
                let config = Config::parse(&text)
                    .with_context(|| format!("invalid config in {}", path.display()))?;
                drop(
                    Languages::new(&text, config.grammars.clone(), cache_directory())
                        .with_context(|| format!("invalid config in {}", path.display()))?,
                );
                (config, format!("config ok: {}", path.display()))
            }
            None => (
                Config::default(),
                "no config file, so the defaults are used".to_owned(),
            ),
        },
        None => (
            Config::default(),
            "no config file, so the defaults are used".to_owned(),
        ),
    };
    theme::load(&config.theme)?;
    Ok(format!("{source}\ntheme ok: {}", config.theme))
}

fn default_languages() -> Languages {
    Languages::new("", Config::default().grammars, cache_directory())
        .expect("the default config has valid languages")
}

fn load_from(path: &Path) -> Result<(Config, Languages)> {
    let text = read(path)?.unwrap_or_default();
    let context = || format!("invalid config in {}", path.display());
    let config = Config::parse(&text).with_context(context)?;
    let languages =
        Languages::new(&text, config.grammars.clone(), cache_directory()).with_context(context)?;
    Ok((config, languages))
}

/// What `error` says with what caused it, on one line, as a message shows it. A TOML error
/// quotes the lines around the mistake, which is more than a row holds.
pub(crate) fn one_line(error: &anyhow::Error) -> String {
    format!("{error:#}")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use std::process;

    use super::*;

    #[test]
    fn no_file_is_the_default_config_and_writes_nothing() {
        let path = env::temp_dir()
            .join("wend-no-such-directory")
            .join("config.toml");

        assert_eq!(load_from(&path).unwrap().0, Config::default());
        assert!(!path.exists(), "reading never creates the file");
    }

    #[test]
    fn a_file_that_doesnt_parse_is_an_error_that_load_from_returns() {
        let path = env::temp_dir().join(format!("wend-bad-config-{}.toml", process::id()));
        fs::write(&path, "[scroll]\nmargin = \"wide\"\n").unwrap();

        let result = load_from(&path);
        fs::remove_file(&path).unwrap();

        assert!(
            result.is_err(),
            "a mistake in the file is shown, not ignored"
        );
    }

    #[test]
    fn a_problem_is_said_on_one_line_with_what_caused_it() {
        let error = anyhow::anyhow!("the config has a setting\nthat is   wrong")
            .context("invalid config in a.toml");

        assert_eq!(
            one_line(&error),
            "invalid config in a.toml: the config has a setting that is wrong"
        );
    }
}
