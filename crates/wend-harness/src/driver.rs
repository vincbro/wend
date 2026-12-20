use crate::{Command, Error, Event, Feature, Result, Task};

/// How the command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    /// Stopped by a signal, so it has no code.
    Killed,
}

/// Everything wend knows about one agent CLI. A driver implements `name`, `supports`, `build`
/// and `parser`, and what runs it calls `command`.
pub trait Driver {
    /// What the CLI is called, for a project that says which ones may touch it.
    fn name(&self) -> &'static str;

    /// Whether the CLI can do `feature`.
    fn supports(&self, feature: Feature) -> bool;

    /// The command that runs `task`. It is only called for a task that asks for what
    /// [`supports`](Self::supports) says the CLI can do.
    fn build(&self, task: &Task) -> Command;

    /// A parser for the output of one run of the command.
    fn parser(&self) -> Box<dyn Parser>;

    /// The command that runs `task`, or the first thing it asks for that the CLI can't do. A
    /// driver is never asked for what it can't do, so nothing the user asked for is dropped
    /// without a word.
    fn command(&self, task: &Task) -> Result<Command> {
        if let Some(feature) = task.features().find(|&feature| !self.supports(feature)) {
            return Err(Error::Unsupported(feature));
        }
        Ok(self.build(task))
    }
}

/// Turns what a command prints into [`Event`]s, for one run.
///
/// The frontend calls `feed` with each piece of the output as it is read, in any size, and
/// `finish` once with how the command ended. After `finish` the run has said whether it
/// succeeded: if it wasn't `Finished` already, it is `Failed` now.
pub trait Parser {
    /// Reads the next bytes of the output. `events` is cleared first and then holds what these
    /// bytes finished, so the frontend reuses one.
    fn feed(&mut self, bytes: &[u8], events: &mut Vec<Event>);

    /// The command has ended with `exit` and `stderr` is what it wrote there. `events` is cleared
    /// first, as for `feed`.
    fn finish(&mut self, exit: Exit, stderr: &[u8], events: &mut Vec<Event>);
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::Effort;

    /// A CLI that can do nothing a task could ask for.
    struct Bare;

    impl Driver for Bare {
        fn name(&self) -> &'static str {
            "bare"
        }

        fn supports(&self, _feature: Feature) -> bool {
            false
        }

        fn build(&self, task: &Task) -> Command {
            Command {
                program: "bare".into(),
                arguments: [task.prompt.clone()].into(),
                directory: task.directory.clone(),
                environment: Box::default(),
                input: None,
            }
        }

        fn parser(&self) -> Box<dyn Parser> {
            unreachable!("no test runs it")
        }
    }

    #[test]
    fn a_plain_task_runs_on_a_cli_with_no_features() {
        let task = Task::new("hi", Path::new("."));
        assert!(Bare.command(&task).is_ok());
    }

    #[test]
    fn a_task_that_asks_for_what_the_cli_lacks_says_which() {
        let mut task = Task::new("hi", Path::new("."));
        task.effort = Some(Effort::High);
        task.session = crate::Session::Resume("abc".into());

        assert_eq!(
            Bare.command(&task).unwrap_err(),
            Error::Unsupported(Feature::Resume),
            "the first one it asks for that is lacking"
        );
    }
}
