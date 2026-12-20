use wend_harness::{Event, Task, Usage};

/// Names a run for as long as the orchestra lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RunId(pub(crate) usize);

impl RunId {
    /// The run's place in the order the runs were started.
    #[must_use]
    pub fn index(self) -> usize {
        self.0
    }
}

/// How far a run has got. It only moves from `Running` to one of the other two.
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

/// One agent's run of one task, as far as it has got.
///
/// What holds after every call: once the status is not `Running` nothing about the run changes
/// any more, so an event that comes late (a CLI that prints after its result) is dropped.
#[derive(Debug, Clone)]
pub struct Run {
    id: RunId,
    runner: Box<str>,
    task: Task,
    status: Status,
    session: Option<Box<str>>,
    reply: String,
    tools: Vec<ToolCall>,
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

    /// The session the CLI started, once it has said, for a later task to resume.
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

    #[must_use]
    pub fn usage(&self) -> Option<Usage> {
        self.usage
    }

    pub(crate) fn apply(&mut self, event: Event) {
        if self.is_over() {
            return;
        }
        match event {
            Event::Started { session } => self.session = Some(session),
            Event::Text(text) => self.reply.push_str(&text),
            // Reasoning is for a view that shows it, which nothing does yet
            Event::Thinking(_) => {}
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
                let call = self.tools.iter_mut().rev().find(|call| call.id == id);
                if let Some(call) = call {
                    call.output = Some(ToolOutput {
                        text: output,
                        is_error,
                    });
                }
            }
            Event::Usage(usage) => self.usage = Some(usage),
            Event::Finished { reply } => {
                self.reply = reply.into();
                self.status = Status::Finished;
            }
            Event::Failed(why) => self.status = Status::Failed(why),
        }
    }
}
