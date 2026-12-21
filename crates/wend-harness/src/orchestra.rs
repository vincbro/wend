use std::collections::{HashMap, HashSet};

use crate::{
    Access, Choice, Event, InputKind, InputOption, InputRequest, OptionKind, Reply, Run, RunId,
    Task,
};

/// Names of the built-in MCP tools exposed by `wend mcp`.
pub const WEND_MCP_TOOLS: &[&str] = &[
    "wend_list_tasks",
    "wend_create_task",
    "wend_ask_inbox",
    "wend_answer_inbox",
    "wend_list_inbox",
    "wend_propose_wisdom",
];

/// Whether a tool prompt refers to one of wend's own MCP tools.
#[must_use]
pub fn is_wend_mcp_tool(prompt: &str) -> bool {
    WEND_MCP_TOOLS.iter().any(|name| prompt.contains(name))
}

/// How [`Orchestra`] handles [`Event::NeedsInput`] permission requests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PermissionPolicy {
    /// Headless mode: decide immediately from `Task::access` and emit [`Effect::Reply`].
    #[default]
    Automatic,
    /// Interactive mode: auto-allow read-only, `Access::Full`, wend MCP tools, and remembered
    /// `AllowAlways` rules, and emit [`Effect::AskUser`] for everything else.
    Interactive,
}

/// Something the frontend is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Run `task` on the driver named `runner`, and give every event of it back as `run`'s.
    Start {
        run: RunId,
        runner: Box<str>,
        task: Box<Task>,
    },
    /// Send `reply` to `run`'s protocol in answer to an earlier [`Event::NeedsInput`].
    Reply { run: RunId, reply: Reply },
    /// Ask the user to answer `request` for `run` and pass the answer back via
    /// [`Orchestra::record_reply`].
    AskUser { run: RunId, request: InputRequest },
}

/// Every run, and what to start. A frontend submits tasks, does the effects that come back, and
/// gives it the events of each run as they happen.
///
/// What holds after every public call: the runs are in the order they were submitted and each
/// one's id is its place.
#[derive(Debug, Default)]
pub struct Orchestra {
    runs: Vec<Run>,
    policy: PermissionPolicy,
    always_allowed: HashSet<(InputKind, Box<str>)>,
    pending_inputs: HashMap<(RunId, Box<str>), InputRequest>,
}

impl Orchestra {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_policy(policy: PermissionPolicy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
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
            task: Box::new(task),
        });
        self.check_invariants();
        id
    }

    /// Reopens a finished warm run for a follow-up turn so subsequent events are processed.
    /// Returns `true` when `run` exists and was in `Status::Finished`.
    pub fn reopen(&mut self, run: RunId) -> bool {
        let Some(entry) = self.runs.get_mut(run.0) else {
            return false;
        };
        let reopened = entry.reopen();
        self.check_invariants();
        reopened
    }

    /// Records the user's answer to an earlier [`Effect::AskUser`] so `AllowAlways` choices are
    /// remembered for future requests in interactive mode.
    pub fn record_reply(&mut self, run: RunId, reply: &Reply) {
        let Some(request) = self.pending_inputs.remove(&(run, reply.id.clone())) else {
            return;
        };
        if let Choice::Option(option_id) = &reply.choice
            && request
                .options
                .iter()
                .any(|option| option.id == *option_id && option.kind == OptionKind::AllowAlways)
        {
            let key = (request.kind, permission_key(&request.prompt));
            self.always_allowed.insert(key);
        }
    }

    /// Tells it what happened in `run`. `effects` is cleared first and holds anything the
    /// frontend must do in response (such as replying to a permission request). An event of a run
    /// that doesn't exist, or that is over, is dropped: the frontend may not know yet.
    pub fn event(&mut self, run: RunId, event: Event, effects: &mut Vec<Effect>) {
        effects.clear();
        if let Some(entry) = self.runs.get_mut(run.0) {
            let needs_input = if !entry.is_over()
                && let Event::NeedsInput(request) = &event
            {
                Some((entry.task().access, request.clone()))
            } else {
                None
            };
            entry.apply(event);
            if let Some((access, request)) = needs_input {
                self.handle_needs_input(run, access, &request, effects);
            }
        }
        self.check_invariants();
    }

    fn handle_needs_input(
        &mut self,
        run: RunId,
        access: Access,
        request: &InputRequest,
        effects: &mut Vec<Effect>,
    ) {
        if self.policy == PermissionPolicy::Automatic {
            let reply = decide_input(access, request);
            effects.push(Effect::Reply { run, reply });
            return;
        }
        let key = (request.kind, permission_key(&request.prompt));
        let auto_allow = request.kind == InputKind::ReadOnly
            || access == Access::Full
            || is_wend_mcp_tool(&request.prompt)
            || self.always_allowed.contains(&key);
        if auto_allow && let Some(reply) = allow_reply(request) {
            effects.push(Effect::Reply { run, reply });
            return;
        }
        self.pending_inputs
            .insert((run, request.id.clone()), request.clone());
        effects.push(Effect::AskUser {
            run,
            request: request.clone(),
        });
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

fn decide_input(access: Access, request: &InputRequest) -> Reply {
    let allow = match access {
        Access::Full => true,
        Access::Edit => matches!(request.kind, InputKind::ReadOnly | InputKind::Edit),
        Access::ReadOnly => matches!(request.kind, InputKind::ReadOnly),
    };
    let preferred = if allow {
        [OptionKind::AllowOnce, OptionKind::AllowAlways]
    } else {
        [OptionKind::RejectOnce, OptionKind::RejectAlways]
    };
    let choice = pick_option(&request.options, preferred)
        .map_or(Choice::Cancel, |option| Choice::Option(option.id.clone()));
    Reply {
        id: request.id.clone(),
        choice,
    }
}

fn allow_reply(request: &InputRequest) -> Option<Reply> {
    let option = pick_option(
        &request.options,
        [OptionKind::AllowOnce, OptionKind::AllowAlways],
    )?;
    Some(Reply {
        id: request.id.clone(),
        choice: Choice::Option(option.id.clone()),
    })
}

fn permission_key(prompt: &str) -> Box<str> {
    let head = prompt
        .split_once(':')
        .map_or(prompt, |(prefix, _)| prefix)
        .trim();
    head.into()
}

fn pick_option(options: &[InputOption], preferred: [OptionKind; 2]) -> Option<&InputOption> {
    preferred
        .into_iter()
        .find_map(|kind| options.iter().find(|option| option.kind == kind))
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{Status, SubagentState, Usage};

    fn task() -> Task {
        Task::new("hi", Path::new("."))
    }

    #[test]
    fn a_submitted_task_is_a_running_run_and_a_start_effect() {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();

        let id = orchestra.submit("agy", task(), &mut effects);

        assert_eq!(
            effects,
            [Effect::Start {
                run: id,
                runner: "agy".into(),
                task: Box::new(task()),
            }]
        );
        assert_eq!(orchestra.run(id).unwrap().status(), &Status::Running);
        assert!(!orchestra.is_idle());
    }

    #[test]
    fn a_run_collects_tools_subagents_and_reply() {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();
        let id = orchestra.submit("agy", task(), &mut effects);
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
            Event::Subagent {
                id: "c1".into(),
                title: Some("Worker".into()),
                state: SubagentState::Running,
            },
            Event::Subagent {
                id: "c2".into(),
                title: None,
                state: SubagentState::Running,
            },
            Event::Subagent {
                id: "c1".into(),
                title: None,
                state: SubagentState::Idle,
            },
            Event::Usage(Usage {
                input_tokens: 3,
                output_tokens: 4,
                cost_micros: None,
                context_size: None,
            }),
        ] {
            orchestra.event(id, event, &mut effects);
        }

        let run = orchestra.run(id).unwrap();
        assert_eq!(run.session(), Some("s1"));
        assert_eq!(run.reply(), "hello", "the text so far, as it streams");
        assert_eq!(run.tools()[0].output.as_ref().unwrap().text.as_ref(), "ok");
        assert_eq!(run.active_subagents(), 1, "c1 went idle, c2 is running");
        assert_eq!(run.subagents()[0].title.as_deref(), Some("Worker"));
        assert_eq!(run.usage().unwrap().output_tokens, 4);
        assert!(!run.is_over());

        orchestra.event(
            id,
            Event::Finished {
                reply: "hello!".into(),
            },
            &mut effects,
        );
        assert_eq!(orchestra.run(id).unwrap().reply(), "hello!");
        assert!(orchestra.is_idle());
    }

    #[test]
    fn needs_input_is_answered_according_to_task_access() {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();
        let mut full = task();
        full.access = Access::Full;
        let full_id = orchestra.submit("agy", full, &mut effects);
        let read_id = orchestra.submit("agy", task(), &mut effects);

        let request = InputRequest {
            id: "5".into(),
            prompt: "Edit lib.rs".into(),
            kind: InputKind::Edit,
            options: [
                InputOption {
                    id: "allow".into(),
                    label: "Allow once".into(),
                    kind: OptionKind::AllowOnce,
                },
                InputOption {
                    id: "reject".into(),
                    label: "Reject".into(),
                    kind: OptionKind::RejectOnce,
                },
            ]
            .into(),
        };

        orchestra.event(full_id, Event::NeedsInput(request.clone()), &mut effects);
        assert_eq!(
            effects,
            [Effect::Reply {
                run: full_id,
                reply: Reply {
                    id: "5".into(),
                    choice: Choice::Option("allow".into()),
                }
            }]
        );

        orchestra.event(read_id, Event::NeedsInput(request), &mut effects);
        assert_eq!(
            effects,
            [Effect::Reply {
                run: read_id,
                reply: Reply {
                    id: "5".into(),
                    choice: Choice::Option("reject".into()),
                }
            }]
        );

        let read_request = InputRequest {
            id: "6".into(),
            prompt: "Read lib.rs".into(),
            kind: InputKind::ReadOnly,
            options: [InputOption {
                id: "allow".into(),
                label: "Allow once".into(),
                kind: OptionKind::AllowOnce,
            }]
            .into(),
        };
        orchestra.event(read_id, Event::NeedsInput(read_request), &mut effects);
        assert_eq!(
            effects,
            [Effect::Reply {
                run: read_id,
                reply: Reply {
                    id: "6".into(),
                    choice: Choice::Option("allow".into()),
                }
            }],
            "read-only tools are allowed even on Access::ReadOnly"
        );
    }

    #[test]
    fn what_comes_after_the_end_changes_nothing() {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();
        let id = orchestra.submit("agy", task(), &mut effects);
        orchestra.event(id, Event::Failed("no".into()), &mut effects);
        orchestra.event(id, Event::Text("late".into()), &mut effects);
        orchestra.event(
            id,
            Event::Finished {
                reply: "late".into(),
            },
            &mut effects,
        );

        let run = orchestra.run(id).unwrap();
        assert_eq!(run.status(), &Status::Failed("no".into()));
        assert_eq!(run.reply(), "");
    }

    #[test]
    fn two_runs_do_not_mix_their_events() {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();
        let first = orchestra.submit("agy", task(), &mut effects);
        let second = orchestra.submit("agy", task(), &mut effects);
        orchestra.event(first, Event::Text("a".into()), &mut effects);
        orchestra.event(second, Event::Text("b".into()), &mut effects);

        assert_eq!(orchestra.run(first).unwrap().reply(), "a");
        assert_eq!(orchestra.run(second).unwrap().reply(), "b");
    }

    #[test]
    fn reopening_a_finished_run_processes_follow_up_turn_events() {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();
        let id = orchestra.submit("agy", task(), &mut effects);
        orchestra.event(
            id,
            Event::Finished {
                reply: "turn 1".into(),
            },
            &mut effects,
        );
        assert!(orchestra.run(id).unwrap().is_over());

        assert!(orchestra.reopen(id));
        assert!(!orchestra.run(id).unwrap().is_over());
        assert_eq!(orchestra.run(id).unwrap().reply(), "");

        let read_request = InputRequest {
            id: "7".into(),
            prompt: "Read file".into(),
            kind: InputKind::ReadOnly,
            options: [InputOption {
                id: "allow".into(),
                label: "Allow once".into(),
                kind: OptionKind::AllowOnce,
            }]
            .into(),
        };
        orchestra.event(id, Event::NeedsInput(read_request), &mut effects);
        assert_eq!(
            effects,
            [Effect::Reply {
                run: id,
                reply: Reply {
                    id: "7".into(),
                    choice: Choice::Option("allow".into()),
                }
            }]
        );
        orchestra.event(id, Event::Text("turn 2".into()), &mut effects);
        assert_eq!(orchestra.run(id).unwrap().reply(), "turn 2");
    }

    #[test]
    fn an_event_of_a_run_that_does_not_exist_is_dropped() {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();
        orchestra.event(RunId(7), Event::Text("a".into()), &mut effects);
        assert!(orchestra.runs().is_empty());
        assert_eq!(effects, []);
    }

    #[test]
    fn reopen_only_succeeds_for_finished_runs() {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();
        let id = orchestra.submit("agy", task(), &mut effects);
        assert!(!orchestra.reopen(id), "running run cannot be reopened");
        orchestra.event(id, Event::Failed("boom".into()), &mut effects);
        assert!(!orchestra.reopen(id), "failed run is terminal");
    }

    #[test]
    fn interactive_policy_asks_user_and_remembers_allow_always() {
        let mut orchestra = Orchestra::with_policy(PermissionPolicy::Interactive);
        let mut effects = Vec::new();
        let id = orchestra.submit("agy", task(), &mut effects);
        let request = InputRequest {
            id: "r1".into(),
            prompt: "Write: lib.rs".into(),
            kind: InputKind::Edit,
            options: [
                InputOption {
                    id: "once".into(),
                    label: "Allow once".into(),
                    kind: OptionKind::AllowOnce,
                },
                InputOption {
                    id: "always".into(),
                    label: "Allow always".into(),
                    kind: OptionKind::AllowAlways,
                },
            ]
            .into(),
        };
        orchestra.event(id, Event::NeedsInput(request.clone()), &mut effects);
        assert_eq!(
            effects,
            [Effect::AskUser {
                run: id,
                request: request.clone(),
            }]
        );
        orchestra.record_reply(
            id,
            &Reply {
                id: "r1".into(),
                choice: Choice::Option("always".into()),
            },
        );
        let second = InputRequest {
            id: "r2".into(),
            ..request
        };
        orchestra.event(id, Event::NeedsInput(second), &mut effects);
        assert_eq!(
            effects,
            [Effect::Reply {
                run: id,
                reply: Reply {
                    id: "r2".into(),
                    choice: Choice::Option("once".into()),
                },
            }],
            "second matching request is auto-allowed after AllowAlways"
        );
    }
}
