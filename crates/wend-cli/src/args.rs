use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::{Result, bail};
use wend_harness::Access;

use crate::{
    agent,
    grammar::{Task, Which},
};

const HELP: &str = "usage: wend [file]
       wend --ui [scene]
       wend config default | check
       wend theme <name> | list
       wend grammar build [--all] [--force] [name…] | list | clean
       wend agent [--runner agy|opencode] [--model <name>] [--access read|edit|full] <prompt>
       wend mcp [--root <path>]
       wend --help | --version

A file is opened as it is, and the first word is a subcommand only when it is one of
`config`, `theme`, `grammar`, `agent` and `mcp`. To open a file with one of those names, write `wend ./theme`
or `wend -- theme`.";

/// What the command line asks wend to do.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Edit the file at this path, or an unnamed buffer when there is none.
    Edit(Option<Box<Path>>),
    /// Browse every `wend-core` UI element interactively with fixture data.
    Ui(Option<Box<str>>),
    /// Print this text and end, for `--help` and `--version`.
    Print(Box<str>),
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
    /// Run a task on an agent CLI and show what it does.
    Agent(agent::Request),
    /// Run the MCP server over stdio for the project store.
    Mcp { root: Option<Box<Path>> },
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
        Some("agent") => agent(&args[1..]),
        Some("mcp") => mcp(&args[1..]),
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
            let mut names = vec![];
            let mut all = false;
            let mut force = false;
            for word in rest {
                match *word {
                    "--all" => all = true,
                    "--force" => force = true,
                    flag if flag.starts_with('-') => bail!("{usage}"),
                    name => names.push(name.into()),
                }
            }
            if all && !names.is_empty() {
                bail!("{usage}");
            }
            let which = if !names.is_empty() {
                Which::Named(names.into_boxed_slice())
            } else if all {
                Which::All
            } else {
                Which::InUse
            };
            Ok(Command::Grammar(Task::Build { which, force }))
        }
        _ => bail!("{usage}"),
    }
}

fn agent(args: &[OsString]) -> Result<Command> {
    use lexopt::prelude::*;

    let usage = "usage: wend agent [--runner agy|opencode] [--model <name>] [--access read|edit|full] <prompt>";
    let mut prompt: Vec<String> = Vec::new();
    let mut runner: Box<str> = "agy".into();
    let mut model = None;
    let mut access = Access::ReadOnly;
    let mut parser = lexopt::Parser::from_args(args.iter().cloned());
    while let Some(argument) = parser.next()? {
        match argument {
            Long("runner") | Short('r') => runner = parser.value()?.string()?.into(),
            Long("model") | Short('m') => model = Some(parser.value()?.string()?.into()),
            Long("access") => {
                access = match parser.value()?.string()?.as_str() {
                    "read" => Access::ReadOnly,
                    "edit" => Access::Edit,
                    "full" => Access::Full,
                    _ => bail!("{usage}"),
                };
            }
            // Words to the end are the prompt, so it can be written without quotes
            Value(word) => prompt.push(word.string()?),
            _ => bail!("{usage}"),
        }
    }
    if prompt.is_empty() {
        bail!("{usage}");
    }
    Ok(Command::Agent(agent::Request {
        runner,
        prompt: prompt.join(" ").into(),
        model,
        access,
    }))
}

fn mcp(args: &[OsString]) -> Result<Command> {
    use lexopt::prelude::*;

    let usage = "usage: wend mcp [--root <path>]";
    let mut root = None;
    let mut parser = lexopt::Parser::from_args(args.iter().cloned());
    while let Some(argument) = parser.next()? {
        match argument {
            Long("root") => root = Some(PathBuf::from(parser.value()?).into_boxed_path()),
            _ => bail!("{usage}"),
        }
    }
    Ok(Command::Mcp { root })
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
    let mut ui = false;
    let mut scene = None;
    let mut parser = lexopt::Parser::from_args(args);
    while let Some(argument) = parser.next()? {
        match argument {
            Long("ui") => ui = true,
            Value(value) if ui && scene.is_none() => scene = Some(value.string()?.into()),
            Value(_) if ui => bail!("usage: wend --ui [scene]"),
            Value(value) if file.is_none() => file = Some(PathBuf::from(value).into_boxed_path()),
            Value(_) => bail!("only one file can be opened\n\n{HELP}"),
            Long("help") | Short('h') => return Ok(Command::Print(HELP.into())),
            Long("version") | Short('V') => {
                return Ok(Command::Print(
                    format!("wend {}", env!("CARGO_PKG_VERSION")).into(),
                ));
            }
            _ => return Err(argument.unexpected().into()),
        }
    }
    if ui {
        if let Some(first) = file {
            let text = first
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("{} is not text", first.display()))?;
            if scene.is_some() {
                bail!("usage: wend --ui [scene]");
            }
            scene = Some(text.into());
        }
        return Ok(Command::Ui(scene));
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
            Command::Edit(Some(Path::new("src/main.rs").into())),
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
                which: Which::InUse,
                force: false
            })
        );
        assert_eq!(
            parsed(&["grammar", "build", "--force", "rust", "python"]).unwrap(),
            Command::Grammar(Task::Build {
                which: Which::Named(Box::new(["rust".into(), "python".into()])),
                force: true
            })
        );
        assert_eq!(
            parsed(&["grammar", "build", "--all"]).unwrap(),
            Command::Grammar(Task::Build {
                which: Which::All,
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
    fn agent_takes_the_words_after_its_flags_as_the_prompt() {
        assert_eq!(
            parsed(&["agent", "what", "does", "main", "do?"]).unwrap(),
            Command::Agent(agent::Request {
                runner: "agy".into(),
                prompt: "what does main do?".into(),
                model: None,
                access: Access::ReadOnly,
            })
        );
        assert_eq!(
            parsed(&[
                "agent",
                "--runner",
                "opencode",
                "--model",
                "haiku",
                "--access",
                "edit",
                "--",
                "-x is odd"
            ])
            .unwrap(),
            Command::Agent(agent::Request {
                runner: "opencode".into(),
                prompt: "-x is odd".into(),
                model: Some("haiku".into()),
                access: Access::Edit,
            }),
            "after the dashes even a flag is a word of the prompt"
        );
    }

    #[test]
    fn agent_with_the_wrong_words_says_how_to_use_it() {
        for args in [
            &["agent"][..],
            &["agent", "--access", "root", "hi"],
            &["agent", "--nope", "hi"],
            &["agent", "--model"],
        ] {
            let error = parsed(args).unwrap_err().to_string();
            assert!(
                error.starts_with("usage: wend agent") || error.contains("model"),
                "{args:?}: {error}"
            );
        }
    }

    #[test]
    fn a_file_named_like_a_subcommand_is_opened_after_dashes_or_with_a_path() {
        assert_eq!(
            parsed(&["--", "theme"]).unwrap(),
            Command::Edit(Some(Path::new("theme").into()))
        );
        assert_eq!(
            parsed(&["./theme"]).unwrap(),
            Command::Edit(Some(Path::new("./theme").into()))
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

    #[test]
    fn non_utf8_file_path_is_accepted() {
        use std::os::unix::ffi::OsStringExt;

        let raw = OsString::from_vec(vec![b'f', 0xff]);
        assert!(
            matches!(parse(vec![raw]), Ok(Command::Edit(Some(_)))),
            "Unix paths need not be valid UTF-8"
        );
    }

    #[test]
    fn ui_flag_accepts_optional_scene_name() {
        assert_eq!(parsed(&["--ui"]).unwrap(), Command::Ui(None));
        assert_eq!(
            parsed(&["--ui", "diff"]).unwrap(),
            Command::Ui(Some("diff".into()))
        );
        assert!(parsed(&["--ui", "diff", "extra"]).is_err());
    }

    #[test]
    fn mcp_accepts_optional_root_and_rejects_unknown_flags() {
        assert_eq!(parsed(&["mcp"]).unwrap(), Command::Mcp { root: None });
        assert_eq!(
            parsed(&["mcp", "--root", "/tmp/project"]).unwrap(),
            Command::Mcp {
                root: Some(Path::new("/tmp/project").into()),
            }
        );
        assert!(parsed(&["mcp", "--nope"]).is_err());
        assert!(parsed(&["mcp", "extra"]).is_err());
    }
}
