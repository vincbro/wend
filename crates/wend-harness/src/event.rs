use serde::{Deserialize, Serialize};

/// Something an agent did, as far as wend needs to know. What belongs to one CLI or wire
/// protocol stays in its driver, so this stays what they have in common.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum Event {
    /// The agent is running, as the session it names, which a later task can resume.
    Started {
        session: Box<str>,
    },
    /// A piece of its answer as it is written. The pieces put together are the reply.
    Text(Box<str>),
    /// A piece of its reasoning, for an agent that shows it.
    Thinking(Box<str>),
    /// It used a tool, which `id` names for its result. `input` is what the tool was given, as
    /// the JSON text the agent shows.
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
    /// A child subagent reported a state change inside this session.
    Subagent {
        id: Box<str>,
        title: Option<Box<str>>,
        state: SubagentState,
    },
    /// The agent paused and asked the caller to decide before it continues.
    NeedsInput(InputRequest),
    Usage(Usage),
    /// It is done, with its whole reply.
    Finished {
        reply: Box<str>,
    },
    /// It stopped without an answer, and why.
    Failed(Box<str>),
}

/// Whether a child subagent inside an ACP session is actively running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentState {
    Running,
    Idle,
    NeedsInput,
}

/// What an agent is asking for mid-run, such as a tool permission or a choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputRequest {
    /// Opaque id the driver uses to match a [`Reply`] back to the agent's request.
    pub id: Box<str>,
    /// Short description of what the agent is asking to do.
    pub prompt: Box<str>,
    /// What kind of side effect the request asks for, so access policy can allow or deny it.
    pub kind: InputKind,
    /// Choices offered by the agent, if any.
    pub options: Box<[InputOption]>,
}

/// Broad side-effect category of an [`InputRequest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    ReadOnly,
    Edit,
    Execute,
    Other,
}

/// One choice offered in an [`InputRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputOption {
    pub id: Box<str>,
    pub label: Box<str>,
    pub kind: OptionKind,
}

/// What selecting an [`InputOption`] means, independent of any one protocol's labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
    Other,
}

/// The caller's answer to an earlier [`Event::NeedsInput`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub id: Box<str>,
    pub choice: Choice,
}

/// What the caller decided for an [`InputRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Pick one of the offered [`InputOption`]s by its `id`.
    Option(Box<str>),
    /// Decline or cancel without choosing an option.
    Cancel,
}

/// What a run used. Tokens count everything read, what was cached included. The cost is in
/// millionths of a US dollar, for an agent that says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_micros: Option<u64>,
    /// Context window capacity in tokens, when reported by the ACP agent.
    #[serde(default)]
    pub context_size: Option<u64>,
}

impl Usage {
    /// Returns context window utilization as a whole percentage (`0..=100`) when `context_size`
    /// is known and non-zero.
    #[must_use]
    pub fn context_percent(self) -> Option<u8> {
        let size = self.context_size.filter(|&size| size > 0)?;
        let percent = self.input_tokens.saturating_mul(100) / size;
        Some(u8::try_from(percent.min(100)).unwrap_or(100))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_percent_handles_zero_clamping_and_saturation() {
        let check = |input_tokens, context_size, expected| {
            let usage = Usage {
                input_tokens,
                output_tokens: 0,
                cost_micros: None,
                context_size,
            };
            assert_eq!(usage.context_percent(), expected);
        };
        check(500, None, None);
        check(500, Some(0), None);
        check(0, Some(1000), Some(0));
        check(250, Some(1000), Some(25));
        check(1500, Some(1000), Some(100));
        check(u64::MAX, Some(1000), Some(100));
    }
}
