//! The messages of Claude Code's `stream-json` output that wend reads, and nothing of the rest:
//! every other message and every other field is skipped by serde.

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Line {
    System {
        subtype: Box<str>,
        session_id: Option<Box<str>>,
    },
    /// A piece of a message as it is written, sent because of `--include-partial-messages`.
    StreamEvent { event: StreamEvent },
    /// A whole message. Its text was streamed already, so only its tool uses are read.
    Assistant { message: Message },
    /// What the tools gave back, which Claude Code sends as a message of the user's.
    User { message: Message },
    Result {
        subtype: Box<str>,
        is_error: bool,
        result: Option<Box<str>>,
        usage: Option<Usage>,
        total_cost_usd: Option<f64>,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum StreamEvent {
    ContentBlockDelta {
        delta: Delta,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Delta {
    #[serde(rename = "text_delta")]
    Text { text: Box<str> },
    #[serde(rename = "thinking_delta")]
    Thinking { thinking: Box<str> },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Message {
    pub(crate) content: Content,
}

/// A message's content is a text or a list of blocks.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum Content {
    Text(
        #[allow(
            dead_code,
            reason = "only the blocks are read, but a text must still parse"
        )]
        Box<str>,
    ),
    Blocks(Box<[Block]>),
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Usage {
    #[serde(rename = "input_tokens")]
    pub(crate) input: u64,
    #[serde(rename = "cache_creation_input_tokens")]
    pub(crate) cache_creation: u64,
    #[serde(rename = "cache_read_input_tokens")]
    pub(crate) cache_read: u64,
    #[serde(rename = "output_tokens")]
    pub(crate) output: u64,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Block {
    ToolUse {
        id: Box<str>,
        name: Box<str>,
        input: Value,
    },
    ToolResult {
        tool_use_id: Box<str>,
        content: Option<Value>,
        is_error: Option<bool>,
    },
    #[serde(other)]
    Other,
}
