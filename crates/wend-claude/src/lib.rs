//! Claude Code as a [`wend_harness::Driver`]: the command that runs a task in its headless mode,
//! and the parser of the stream it prints.
//!
//! Everything that is Claude Code's own stays here: its flags, the shape of its stream and which
//! of its messages wend cares about.

mod parser;
mod wire;

use parser::ClaudeParser;
use wend_harness::{Access, Command, Driver, Effort, Feature, Parser, Session, Task};

/// The tools an agent may use to read, and only read.
const READ_TOOLS: &str = "Read,Glob,Grep";
/// What an agent that may edit files has as well.
const EDIT_TOOLS: &str = "Read,Glob,Grep,Edit,Write";

/// Claude Code, started as `program`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claude {
    pub program: Box<str>,
}

impl Default for Claude {
    fn default() -> Self {
        Self {
            program: "claude".into(),
        }
    }
}

impl Driver for Claude {
    fn name(&self) -> &'static str {
        "claude"
    }

    fn supports(&self, feature: Feature) -> bool {
        match feature {
            Feature::Resume
            | Feature::Effort
            | Feature::Instructions
            | Feature::Schema
            | Feature::ExtraDirectories
            | Feature::StreamedText => true,
        }
    }

    fn build(&self, task: &Task) -> Command {
        let mut arguments: Vec<Box<str>> = [
            "--print",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            // The servers in the user's own config would load into every agent, and they have
            // tools that aren't ours to allow
            "--strict-mcp-config",
        ]
        .map(Box::from)
        .into();
        access(task.access, &mut arguments);
        optional(&mut arguments, task);
        // After `--`, so a prompt that starts with a dash is not read as a flag
        arguments.extend([Box::from("--"), task.prompt.clone()]);
        Command {
            program: self.program.clone(),
            arguments: arguments.into(),
            directory: task.directory.clone(),
            environment: Box::default(),
            input: None,
        }
    }

    fn parser(&self) -> Box<dyn Parser> {
        Box::new(ClaudeParser::new())
    }
}

/// What the agent may do, as Claude Code's permission mode and the tools it has.
fn access(access: Access, arguments: &mut Vec<Box<str>>) {
    // `dontAsk` turns a request for a permission into a refusal, which is what a run with
    // nobody to ask has to do, and the tools named are the ones it may use without asking
    let (tools, mode) = match access {
        Access::ReadOnly => (Some(READ_TOOLS), "dontAsk"),
        Access::Edit => (Some(EDIT_TOOLS), "acceptEdits"),
        Access::Full => (None, "bypassPermissions"),
    };
    if let Some(tools) = tools {
        arguments.extend(["--tools", tools, "--allowed-tools", tools].map(Box::from));
    }
    arguments.extend(["--permission-mode", mode].map(Box::from));
}

/// The flags for what a task may leave out.
fn optional(arguments: &mut Vec<Box<str>>, task: &Task) {
    if let Some(model) = &task.model {
        arguments.extend([Box::from("--model"), model.clone()]);
    }
    if let Session::Resume(session) = &task.session {
        arguments.extend([Box::from("--resume"), session.clone()]);
    }
    if let Some(instructions) = &task.instructions {
        arguments.extend([Box::from("--append-system-prompt"), instructions.clone()]);
    }
    if let Some(effort) = task.effort {
        arguments.extend([Box::from("--effort"), effort_name(effort).into()]);
    }
    if let Some(schema) = &task.schema {
        arguments.extend([Box::from("--json-schema"), schema.clone()]);
    }
    for directory in &task.directories {
        arguments.extend([
            Box::from("--add-dir"),
            directory.to_string_lossy().as_ref().into(),
        ]);
    }
}

fn effort_name(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::ExtraHigh => "xhigh",
        Effort::Max => "max",
    }
}

/// Runs the examples in the README as doctests, so they can't go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn arguments(task: &Task) -> Vec<String> {
        let command = Claude::default().command(task).unwrap();
        command.arguments.iter().map(ToString::to_string).collect()
    }

    fn task(access: Access) -> Task {
        Task {
            access,
            ..Task::new("--what is this", Path::new("/work"))
        }
    }

    fn has_pair(arguments: &[String], flag: &str, value: &str) -> bool {
        arguments
            .windows(2)
            .any(|pair| pair[0] == flag && pair[1] == value)
    }

    #[test]
    fn the_prompt_comes_last_after_a_double_dash() {
        let arguments = arguments(&task(Access::ReadOnly));
        assert_eq!(
            arguments[arguments.len() - 2..],
            ["--", "--what is this"],
            "a prompt that starts with a dash is not a flag"
        );
    }

    #[test]
    fn a_read_only_task_has_no_tool_that_writes() {
        let arguments = arguments(&task(Access::ReadOnly));
        assert!(has_pair(&arguments, "--permission-mode", "dontAsk"));
        assert!(arguments.iter().all(|argument| !argument.contains("Edit")));
        assert!(arguments.iter().all(|argument| !argument.contains("Bash")));
    }

    #[test]
    fn an_editing_task_may_edit_and_accepts_it() {
        let arguments = arguments(&task(Access::Edit));
        assert!(has_pair(&arguments, "--permission-mode", "acceptEdits"));
        assert!(arguments.iter().any(|argument| argument.contains("Edit")));
    }

    #[test]
    fn a_full_task_names_no_tools_and_skips_the_asking() {
        let arguments = arguments(&task(Access::Full));
        assert!(has_pair(
            &arguments,
            "--permission-mode",
            "bypassPermissions"
        ));
        assert!(
            !arguments.contains(&"--tools".to_owned()),
            "it keeps them all"
        );
    }

    #[test]
    fn no_server_of_the_users_is_loaded() {
        let arguments = arguments(&task(Access::ReadOnly));
        assert!(arguments.contains(&"--strict-mcp-config".to_owned()));
        assert!(!arguments.contains(&"--mcp-config".to_owned()));
    }

    #[test]
    fn a_task_that_asks_for_nothing_extra_adds_no_flag() {
        let arguments = arguments(&task(Access::ReadOnly));
        for flag in [
            "--model",
            "--resume",
            "--append-system-prompt",
            "--effort",
            "--json-schema",
            "--add-dir",
        ] {
            assert!(!arguments.contains(&flag.to_owned()), "{flag}");
        }
    }

    #[test]
    fn everything_a_task_asks_for_is_passed() {
        let mut task = task(Access::ReadOnly);
        task.model = Some("haiku".into());
        task.session = Session::Resume("abc".into());
        task.instructions = Some("be brief".into());
        task.effort = Some(Effort::ExtraHigh);
        task.schema = Some("{\"type\":\"object\"}".into());
        task.directories = [Path::new("/a").into(), Path::new("/b").into()].into();

        let arguments = arguments(&task);
        assert!(has_pair(&arguments, "--model", "haiku"));
        assert!(has_pair(&arguments, "--resume", "abc"));
        assert!(has_pair(&arguments, "--append-system-prompt", "be brief"));
        assert!(has_pair(&arguments, "--effort", "xhigh"));
        assert!(has_pair(
            &arguments,
            "--json-schema",
            "{\"type\":\"object\"}"
        ));
        assert!(has_pair(&arguments, "--add-dir", "/a"));
        assert!(has_pair(&arguments, "--add-dir", "/b"));
    }

    #[test]
    fn the_command_runs_in_the_tasks_folder() {
        let command = Claude::default().command(&task(Access::ReadOnly)).unwrap();
        assert_eq!(&*command.directory, Path::new("/work"));
    }
}
