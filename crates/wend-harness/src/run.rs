use crate::{Event, SubagentState, Task, Usage};

/// Names a run for as long as the orchestra lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RunId(pub(crate) usize);

impl RunId {
    /// Builds a run id from a 0-based index, for fixtures and replays.
    #[must_use]
    pub const fn from_index(index: usize) -> Self {
        Self(index)
    }

    /// The run's place in the order the runs were started.
    #[must_use]
    pub fn index(self) -> usize {
        self.0
    }
}

/// How far a run has got. `Running` moves to `Finished` or `Failed`; a `Finished` warm run may
/// return to `Running` via [`Orchestra::reopen`](crate::Orchestra::reopen), while `Failed` is
/// terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Running,
    Finished,
    Failed(Box<str>),
}

/// A tool the agent used, and what it gave back once that is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub id: Box<str>,
    pub name: Box<str>,
    pub input: Box<str>,
    pub output: Option<ToolOutput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub text: Box<str>,
    pub is_error: bool,
}

/// A child subagent reported by an ACP session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subagent {
    pub id: Box<str>,
    pub title: Option<Box<str>>,
    pub state: SubagentState,
}

/// One agent's run of one task, as far as it has got.
///
/// What holds after every call: while the status is not `Running`, incoming events are dropped
/// without changing the run. A `Finished` run may be reopened for a follow-up turn; `Failed` is
/// terminal.
#[derive(Debug, Clone)]
pub struct Run {
    id: RunId,
    runner: Box<str>,
    task: Task,
    status: Status,
    session: Option<Box<str>>,
    reply: String,
    tools: Vec<ToolCall>,
    subagents: Vec<Subagent>,
    usage: Option<Usage>,
}

impl Run {
    pub(crate) fn new(id: RunId, runner: &str, task: Task) -> Self {
        Self {
            id,
            runner: runner.into(),
            task,
            status: Status::Running,
            session: None,
            reply: String::new(),
            tools: Vec::new(),
            subagents: Vec::new(),
            usage: None,
        }
    }

    #[must_use]
    pub fn id(&self) -> RunId {
        self.id
    }

    /// The name of the driver that runs it.
    #[must_use]
    pub fn runner(&self) -> &str {
        &self.runner
    }

    #[must_use]
    pub fn task(&self) -> &Task {
        &self.task
    }

    #[must_use]
    pub fn status(&self) -> &Status {
        &self.status
    }

    #[must_use]
    pub fn is_over(&self) -> bool {
        self.status != Status::Running
    }

    /// The session the agent started, once it has said, for a later task to resume.
    #[must_use]
    pub fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    /// What the agent has written so far, and all of it once the run has finished.
    #[must_use]
    pub fn reply(&self) -> &str {
        &self.reply
    }

    #[must_use]
    pub fn tools(&self) -> &[ToolCall] {
        &self.tools
    }

    /// All child subagents seen during this run.
    #[must_use]
    pub fn subagents(&self) -> &[Subagent] {
        &self.subagents
    }

    /// Number of child subagents currently running (or waiting on input) inside this session.
    #[must_use]
    pub fn active_subagents(&self) -> usize {
        self.subagents
            .iter()
            .filter(|subagent| subagent.state != SubagentState::Idle)
            .count()
    }

    #[must_use]
    pub fn usage(&self) -> Option<Usage> {
        self.usage
    }

    pub(crate) fn reopen(&mut self) -> bool {
        if self.status != Status::Finished {
            return false;
        }
        self.status = Status::Running;
        self.reply.clear();
        true
    }

    pub(crate) fn apply(&mut self, event: Event) {
        if self.is_over() {
            return;
        }
        match event {
            Event::Started { session } => self.session = Some(session),
            Event::Text(text) => self.reply.push_str(&text),
            Event::Thinking(_) | Event::NeedsInput(_) => {}
            Event::Tool { id, name, input } => self.tools.push(ToolCall {
                id,
                name,
                input,
                output: None,
            }),
            Event::ToolResult {
                id,
                output,
                is_error,
            } => {
                if let Some(call) = self.tools.iter_mut().rev().find(|call| call.id == id) {
                    call.output = Some(ToolOutput {
                        text: output,
                        is_error,
                    });
                }
            }
            Event::Subagent { id, title, state } => self.update_subagent(id, title, state),
            Event::Usage(usage) => self.usage = Some(usage),
            Event::Finished { reply } => {
                self.reply = reply.into();
                self.status = Status::Finished;
            }
            Event::Failed(why) => self.status = Status::Failed(why),
        }
    }

    fn update_subagent(&mut self, id: Box<str>, title: Option<Box<str>>, state: SubagentState) {
        if let Some(existing) = self.subagents.iter_mut().find(|child| child.id == id) {
            if title.is_some() {
                existing.title = title;
            }
            existing.state = state;
            return;
        }
        self.subagents.push(Subagent { id, title, state });
    }
}
