use crate::{Command, Error, Event, Feature, Reply, Result, Task};

/// A stdio MCP server to attach to an agent session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    pub name: Box<str>,
    pub command: Box<str>,
    pub args: Box<[Box<str>]>,
}

/// How the command ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    /// Stopped by a signal, so it has no code.
    Killed,
}

/// Everything wend knows about one agent driver. A driver implements `name`, `supports`, `build`
/// and `protocol`, and what runs it calls `command`.
pub trait Driver {
    /// What the driver is called, for a project that says which ones may touch it.
    fn name(&self) -> &str;

    /// Whether the driver can do `feature`.
    fn supports(&self, feature: Feature) -> bool;

    /// The command that runs `task`. It is only called for a task that asks for what
    /// [`supports`](Self::supports) says the driver can do.
    fn build(&self, task: &Task) -> Command;

    /// A bidirectional wire state machine for one run of `task`.
    fn protocol(&self, task: &Task) -> Box<dyn Protocol>;

    /// The command that runs `task`, or the first thing it asks for that the driver can't do. A
    /// driver is never asked for what it can't do, so nothing the user asked for is dropped
    /// without a word.
    fn command(&self, task: &Task) -> Result<Command> {
        if let Some(feature) = task.features().find(|&feature| !self.supports(feature)) {
            return Err(Error::Unsupported(feature));
        }
        Ok(self.build(task))
    }
}

/// Speaks an agent's wire protocol in both directions, for one run, with no I/O of its own.
///
/// The frontend calls `start` once after spawning the command, writes any `outgoing` bytes to
/// the command's input, calls `feed` with each piece of output as it arrives, calls `reply` to
/// answer an [`Event::NeedsInput`], and calls `finish` once with how the command ended. After
/// `finish` the run has said whether it succeeded: if it wasn't `Finished` already, it is
/// `Failed` now.
pub trait Protocol {
    /// Writes any initial bytes to send to the command's input once it has started. `outgoing` is
    /// cleared first.
    fn start(&mut self, outgoing: &mut Vec<u8>) {
        outgoing.clear();
    }

    /// Reads the next bytes of the command's output. Both `events` and `outgoing` are cleared
    /// first and then hold what these bytes produced, so the frontend reuses them.
    fn feed(&mut self, bytes: &[u8], events: &mut Vec<Event>, outgoing: &mut Vec<u8>);

    /// Answers an earlier [`Event::NeedsInput`]. `outgoing` is cleared first and then holds what
    /// to write to the command's input.
    fn reply(&mut self, reply: Reply, outgoing: &mut Vec<u8>) {
        drop(reply);
        outgoing.clear();
    }

    /// Sends a follow-up prompt on a live, idle session. `outgoing` is cleared first; returns
    /// `true` if the protocol accepted the prompt and wrote a request to `outgoing`.
    fn send_prompt(&mut self, _prompt: &str, outgoing: &mut Vec<u8>) -> bool {
        outgoing.clear();
        false
    }

    /// Sends a cancellation notification if a turn is currently in flight. `outgoing` is cleared
    /// first.
    fn cancel(&mut self, outgoing: &mut Vec<u8>) {
        outgoing.clear();
    }

    /// The command has ended with `exit` and `stderr` is what it wrote there. `events` is cleared
    /// first, as for `feed`.
    fn finish(&mut self, exit: Exit, stderr: &[u8], events: &mut Vec<Event>);
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::Effort;

    /// A driver that can do nothing a task could ask for.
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
            }
        }

        fn protocol(&self, _task: &Task) -> Box<dyn Protocol> {
            unreachable!("no test runs it")
        }
    }

    #[test]
    fn a_plain_task_runs_on_a_driver_with_no_features() {
        let task = Task::new("hi", Path::new("."));
        assert!(Bare.command(&task).is_ok());
    }

    #[test]
    fn a_task_that_asks_for_what_the_driver_lacks_says_which() {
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
