use std::{env, ffi::OsString};

use anyhow::{Result, bail};

use crate::grammar::Task;

const HELP: &str = "usage: wend [file]
       wend config default | check
       wend theme <name> | list
       wend grammar build [--all] [--force] [name…] | list | clean
       wend --help | --version

A file is opened as it is, and the first word is a subcommand only when it is one of
`config`, `theme` and `grammar`. To open a file with one of those names, write `wend ./theme`
or `wend -- theme`.";

/// What the command line asks wend to do.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Edit the file at this path, or an unnamed buffer when there is none.
    Edit(Option<String>),
    /// Print this text and end, for `--help` and `--version`.
    Print(String),
    /// Print the default config.
    DefaultConfig,
    /// Read the config and the theme it names, and say what is wrong with them.
    CheckConfig,
    /// Print the built-in theme with this name.
    Theme(Box<str>),
    /// Print the names of the themes that can be used.
    ListThemes,
    /// Build, list or clean the grammars.
    Grammar(Task),
}

pub(crate) fn parse_args() -> Result<Command> {
    parse(env::args_os().skip(1).collect())
}

/// Reads the arguments after the program's name.
fn parse(args: Vec<OsString>) -> Result<Command> {
    // `--` ends the flags, so what follows it is a file even when it is named like a subcommand
    let first = args.first().and_then(|word| word.to_str());
    match first {
        Some("config") => config(&args[1..]),
        Some("theme") => theme(&args[1..]),
        Some("grammar") => grammar(&args[1..]),
        _ => edit(args),
    }
}

fn config(args: &[OsString]) -> Result<Command> {
    match words(args)?.as_slice() {
        ["default"] => Ok(Command::DefaultConfig),
        ["check"] => Ok(Command::CheckConfig),
        _ => bail!("usage: wend config default | check"),
    }
}

fn theme(args: &[OsString]) -> Result<Command> {
    match words(args)?.as_slice() {
        ["list"] => Ok(Command::ListThemes),
        [name] => Ok(Command::Theme((*name).into())),
        _ => bail!("usage: wend theme <name> | list"),
    }
}

fn grammar(args: &[OsString]) -> Result<Command> {
    let usage = "usage: wend grammar build [--all] [--force] [name…] | list | clean";
    let words = words(args)?;
    match words.as_slice() {
        ["list"] => Ok(Command::Grammar(Task::List)),
        ["clean"] => Ok(Command::Grammar(Task::Clean)),
        ["build", rest @ ..] => {
            let mut task = Task::Build {
                names: vec![],
                all: false,
                force: false,
            };
            let Task::Build { names, all, force } = &mut task else {
                bail!("{usage}");
            };
            for word in rest {
                match *word {
                    "--all" => *all = true,
                    "--force" => *force = true,
                    flag if flag.starts_with('-') => bail!("{usage}"),
                    name => names.push(name.to_owned()),
                }
            }
            if *all && !names.is_empty() {
                bail!("{usage}");
            }
            Ok(Command::Grammar(task))
        }
        _ => bail!("{usage}"),
    }
}

/// The arguments as text, which a subcommand takes no flags among.
fn words(args: &[OsString]) -> Result<Vec<&str>> {
    args.iter()
        .map(|word| {
            word.to_str()
                .ok_or_else(|| anyhow::anyhow!("{} is not text", word.display()))
        })
        .collect()
}

fn edit(args: Vec<OsString>) -> Result<Command> {
    use lexopt::prelude::*;

    let mut file = None;
    let mut parser = lexopt::Parser::from_args(args);
    while let Some(argument) = parser.next()? {
        match argument {
            Value(value) if file.is_none() => file = Some(value.string()?),
            Value(_) => bail!("only one file can be opened\n\n{HELP}"),
            Long("help") | Short('h') => return Ok(Command::Print(HELP.to_owned())),
            Long("version") | Short('V') => {
                return Ok(Command::Print(format!(
                    "wend {}",
                    env!("CARGO_PKG_VERSION")
                )));
            }
            _ => return Err(argument.unexpected().into()),
        }
    }
    Ok(Command::Edit(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Command> {
        parse(args.iter().map(OsString::from).collect())
    }

    #[test]
    fn no_arguments_is_an_unnamed_buffer_and_a_word_is_a_file() {
        assert_eq!(parsed(&[]).unwrap(), Command::Edit(None));
        assert_eq!(
            parsed(&["src/main.rs"]).unwrap(),
            Command::Edit(Some("src/main.rs".into())),
            "this is how $EDITOR starts it"
        );
    }

    #[test]
    fn the_subcommands_are_the_first_word() {
        assert_eq!(
            parsed(&["config", "default"]).unwrap(),
            Command::DefaultConfig
        );
        assert_eq!(parsed(&["config", "check"]).unwrap(), Command::CheckConfig);
        assert_eq!(
            parsed(&["theme", "nord"]).unwrap(),
            Command::Theme("nord".into())
        );
        assert_eq!(parsed(&["theme", "list"]).unwrap(), Command::ListThemes);
    }

    #[test]
    fn grammar_builds_lists_and_cleans() {
        assert_eq!(
            parsed(&["grammar", "build"]).unwrap(),
            Command::Grammar(Task::Build {
                names: vec![],
                all: false,
                force: false
            })
        );
        assert_eq!(
            parsed(&["grammar", "build", "--force", "rust", "python"]).unwrap(),
            Command::Grammar(Task::Build {
                names: vec!["rust".into(), "python".into()],
                all: false,
                force: true
            })
        );
        assert_eq!(
            parsed(&["grammar", "build", "--all"]).unwrap(),
            Command::Grammar(Task::Build {
                names: vec![],
                all: true,
                force: false
            })
        );
        assert_eq!(
            parsed(&["grammar", "list"]).unwrap(),
            Command::Grammar(Task::List)
        );
        assert_eq!(
            parsed(&["grammar", "clean"]).unwrap(),
            Command::Grammar(Task::Clean)
        );
    }

    #[test]
    fn grammar_with_the_wrong_words_says_how_to_use_it() {
        for args in [
            &["grammar"][..],
            &["grammar", "nonsense"],
            &["grammar", "build", "--all", "rust"],
            &["grammar", "build", "--nope"],
            &["grammar", "list", "more"],
        ] {
            let error = parsed(args).unwrap_err().to_string();
            assert!(
                error.starts_with("usage: wend grammar"),
                "{args:?}: {error}"
            );
        }
    }

    #[test]
    fn a_file_named_like_a_subcommand_is_opened_after_dashes_or_with_a_path() {
        assert_eq!(
            parsed(&["--", "theme"]).unwrap(),
            Command::Edit(Some("theme".into()))
        );
        assert_eq!(
            parsed(&["./theme"]).unwrap(),
            Command::Edit(Some("./theme".into()))
        );
    }

    #[test]
    fn a_subcommand_with_the_wrong_words_is_an_error_that_says_how_to_use_it() {
        for args in [
            &["config"][..],
            &["config", "nonsense"],
            &["config", "default", "more"],
            &["theme"],
            &["theme", "a", "b"],
        ] {
            let error = parsed(args).unwrap_err().to_string();
            assert!(error.starts_with("usage: wend"), "{args:?}: {error}");
        }
    }

    #[test]
    fn two_files_are_refused_until_there_is_somewhere_to_put_the_second() {
        assert!(parsed(&["a.rs", "b.rs"]).is_err());
    }

    #[test]
    fn help_and_the_version_are_printed() {
        for flag in ["--help", "-h"] {
            let Command::Print(text) = parsed(&[flag]).unwrap() else {
                panic!("{flag} prints");
            };
            assert!(text.starts_with("usage: wend"), "{text}");
        }
        let Command::Print(text) = parsed(&["--version"]).unwrap() else {
            panic!("--version prints");
        };
        assert!(text.starts_with("wend 0."), "{text}");
    }

    #[test]
    fn a_flag_that_does_not_exist_is_an_error() {
        assert!(parsed(&["--no-such-flag"]).is_err());
    }
}
