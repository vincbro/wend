use wend_harness::{Event, Task};

use crate::run::{Run, RunId};

/// Something the frontend is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Run `task` on the driver named `runner`, and give every event of it back as `run`'s.
    Start {
        run: RunId,
        runner: Box<str>,
        task: Task,
    },
}

/// Every run, and what to start. A frontend submits tasks, does the effects that come back, and
/// gives it the events of each run as they happen.
///
/// What holds after every public call: the runs are in the order they were submitted and each
/// one's id is its place.
#[derive(Debug, Default)]
pub struct Orchestra {
    runs: Vec<Run>,
}

impl Orchestra {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a run of `task` on the driver named `runner`. `effects` is cleared and then asks the
    /// frontend to start it.
    pub fn submit(&mut self, runner: &str, task: Task, effects: &mut Vec<Effect>) -> RunId {
        effects.clear();
        let id = RunId(self.runs.len());
        self.runs.push(Run::new(id, runner, task.clone()));
        effects.push(Effect::Start {
            run: id,
            runner: runner.into(),
            task,
        });
        self.check_invariants();
        id
    }

    /// Tells it what happened in `run`. An event of a run that doesn't exist, or that is over, is
    /// dropped: the frontend may not know yet.
    pub fn event(&mut self, run: RunId, event: Event) {
        if let Some(run) = self.runs.get_mut(run.0) {
            run.apply(event);
        }
        self.check_invariants();
    }

    #[must_use]
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    #[must_use]
    pub fn run(&self, run: RunId) -> Option<&Run> {
        self.runs.get(run.0)
    }

    /// Whether every run has ended, which is true of an orchestra with none.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.runs.iter().all(Run::is_over)
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (place, run) in self.runs.iter().enumerate() {
            assert_eq!(
                run.id().0,
                place,
                "a run's id is its place in the order submitted"
            );
        }
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use wend_harness::{Task, Usage};

    use super::*;
    use crate::Status;

    fn task() -> Task {
        Task::new("hi", Path::new("."))
    }

    #[test]
    fn a_submitted_task_is_a_running_run_and_a_start_effect() {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();

        let id = orchestra.submit("claude", task(), &mut effects);

        assert_eq!(
            effects,
            [Effect::Start {
                run: id,
                runner: "claude".into(),
                task: task()
            }]
        );
        assert_eq!(orchestra.run(id).unwrap().status(), &Status::Running);
        assert!(!orchestra.is_idle());
    }

    #[test]
    fn a_run_collects_what_the_agent_did() {
        let mut orchestra = Orchestra::new();
        let id = orchestra.submit("claude", task(), &mut Vec::new());
        for event in [
            Event::Started {
                session: "s1".into(),
            },
            Event::Text("he".into()),
            Event::Text("llo".into()),
            Event::Tool {
                id: "t".into(),
                name: "Read".into(),
                input: "{}".into(),
            },
            Event::ToolResult {
                id: "t".into(),
                output: "ok".into(),
                is_error: false,
            },
            Event::Usage(Usage {
                input_tokens: 3,
                output_tokens: 4,
                cost_micros: None,
            }),
        ] {
            orchestra.event(id, event);
        }

        let run = orchestra.run(id).unwrap();
        assert_eq!(run.session(), Some("s1"));
        assert_eq!(run.reply(), "hello", "the text so far, as it streams");
        assert_eq!(run.tools()[0].output.as_ref().unwrap().text.as_ref(), "ok");
        assert_eq!(run.usage().unwrap().output_tokens, 4);
        assert!(!run.is_over());

        orchestra.event(
            id,
            Event::Finished {
                reply: "hello!".into(),
            },
        );
        assert_eq!(
            orchestra.run(id).unwrap().reply(),
            "hello!",
            "the whole reply replaces it"
        );
        assert!(orchestra.is_idle());
    }

    #[test]
    fn what_comes_after_the_end_changes_nothing() {
        let mut orchestra = Orchestra::new();
        let id = orchestra.submit("claude", task(), &mut Vec::new());
        orchestra.event(id, Event::Failed("no".into()));
        orchestra.event(id, Event::Text("late".into()));
        orchestra.event(
            id,
            Event::Finished {
                reply: "late".into(),
            },
        );

        let run = orchestra.run(id).unwrap();
        assert_eq!(run.status(), &Status::Failed("no".into()));
        assert_eq!(run.reply(), "");
    }

    #[test]
    fn two_runs_do_not_mix_their_events() {
        let mut orchestra = Orchestra::new();
        let first = orchestra.submit("claude", task(), &mut Vec::new());
        let second = orchestra.submit("claude", task(), &mut Vec::new());
        orchestra.event(first, Event::Text("a".into()));
        orchestra.event(second, Event::Text("b".into()));

        assert_eq!(orchestra.run(first).unwrap().reply(), "a");
        assert_eq!(orchestra.run(second).unwrap().reply(), "b");
    }

    #[test]
    fn an_event_of_a_run_that_does_not_exist_is_dropped() {
        let mut orchestra = Orchestra::new();
        orchestra.event(RunId(7), Event::Text("a".into()));
        assert!(orchestra.runs().is_empty());
    }
}
