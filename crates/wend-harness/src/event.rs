/// Something an agent did, as far as wend needs to know. What belongs to one CLI (permissions,
/// its own message kinds) stays in its driver, so this stays what they have in common.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The agent is running, as the session the CLI names, which a later task can resume.
    Started {
        session: Box<str>,
    },
    /// A piece of its answer as it is written. The pieces put together are the reply.
    Text(Box<str>),
    /// A piece of its reasoning, for a CLI that shows it.
    Thinking(Box<str>),
    /// It used a tool, which `id` names for its result. `input` is what the tool was given, as
    /// the JSON text the CLI shows.
    Tool {
        id: Box<str>,
        name: Box<str>,
        input: Box<str>,
    },
    /// What the tool named by `id` gave back.
    ToolResult {
        id: Box<str>,
        output: Box<str>,
        is_error: bool,
    },
    Usage(Usage),
    /// It is done, with its whole reply.
    Finished {
        reply: Box<str>,
    },
    /// It stopped without an answer, and why.
    Failed(Box<str>),
}

/// What a run used. Tokens count everything read, what was cached included. The cost is in
/// millionths of a US dollar, for a CLI that says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_micros: Option<u64>,
}
