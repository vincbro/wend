use az::SaturatingAs;
use serde_json::Value;
use wend_harness::{Event, Exit, Lines, Parser, Usage};

use crate::wire::{self, Block, Content, Delta, Line, StreamEvent};

/// Reads the stream of one run of Claude Code.
///
/// A run is one of two things when it ends: it sent a `result` message, which is its answer or
/// its failure, or it didn't, and `finish` says why from how the command ended.
#[derive(Debug, Default)]
pub(crate) struct ClaudeParser {
    lines: Lines,
    /// Whether the `result` message has come, after which the run has said how it ended.
    is_done: bool,
}

impl ClaudeParser {
    pub(crate) fn new() -> Self {
        Self::default()
    }
}

/// Reads one line of the stream into `events`, and sets `is_done` when it is the result.
fn read(line: &[u8], is_done: &mut bool, events: &mut Vec<Event>) {
    // A line that isn't a message we know is not an error: the stream has more in it than we
    // read, and `finish` still tells a run that never answered
    let Ok(line) = serde_json::from_slice::<Line>(line) else {
        return;
    };
    match line {
        Line::System {
            subtype,
            session_id,
        } if &*subtype == "init" => {
            if let Some(session) = session_id {
                events.push(Event::Started { session });
            }
        }
        Line::StreamEvent {
            event: StreamEvent::ContentBlockDelta { delta },
        } => match delta {
            Delta::Text { text } => events.push(Event::Text(text)),
            Delta::Thinking { thinking } => events.push(Event::Thinking(thinking)),
            Delta::Other => {}
        },
        Line::Assistant { message } | Line::User { message } => blocks(message.content, events),
        Line::Result {
            subtype,
            is_error,
            result,
            usage,
            total_cost_usd,
        } => {
            *is_done = true;
            if let Some(usage) = usage {
                events.push(used(&usage, total_cost_usd));
            }
            let reply = result.unwrap_or_default();
            events.push(if is_error || &*subtype != "success" {
                Event::Failed(failure(&subtype, &reply).into())
            } else {
                Event::Finished { reply }
            });
        }
        Line::System { .. } | Line::StreamEvent { .. } | Line::Other => {}
    }
}

/// The tool uses of an assistant message and the tool results of a user message.
fn blocks(content: Content, events: &mut Vec<Event>) {
    let Content::Blocks(blocks) = content else {
        return;
    };
    for block in blocks {
        match block {
            Block::ToolUse { id, name, input } => events.push(Event::Tool {
                id,
                name,
                input: input.to_string().into(),
            }),
            Block::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => events.push(Event::ToolResult {
                id: tool_use_id,
                output: output_text(content).into(),
                is_error: is_error.unwrap_or(false),
            }),
            Block::Other => {}
        }
    }
}

/// A tool's output is a text, or a list of blocks of which the texts are the output.
fn output_text(content: Option<Value>) -> String {
    match content {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text,
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(other) => other.to_string(),
    }
}

fn used(usage: &wire::Usage, cost: Option<f64>) -> Event {
    Event::Usage(Usage {
        input_tokens: usage.input + usage.cache_creation + usage.cache_read,
        output_tokens: usage.output,
        cost_micros: cost.map(|dollars| (dollars * 1_000_000.0).round().saturating_as()),
    })
}

fn failure(subtype: &str, reply: &str) -> String {
    if reply.is_empty() {
        format!("claude ended with {subtype}")
    } else {
        format!("claude ended with {subtype}: {reply}")
    }
}

impl Parser for ClaudeParser {
    fn feed(&mut self, bytes: &[u8], events: &mut Vec<Event>) {
        events.clear();
        self.lines
            .feed(bytes, |line| read(line, &mut self.is_done, events));
    }

    fn finish(&mut self, exit: Exit, stderr: &[u8], events: &mut Vec<Event>) {
        events.clear();
        self.lines
            .finish(|line| read(line, &mut self.is_done, events));
        if self.is_done {
            return;
        }
        self.is_done = true;
        events.push(Event::Failed(ended_early(exit, stderr).into()));
    }
}

/// Why a run that never sent its result ended, from the last thing it said on its error output.
fn ended_early(exit: Exit, stderr: &[u8]) -> String {
    let how = match exit {
        Exit::Code(code) => format!("claude exited with code {code} before it answered"),
        Exit::Killed => "claude was stopped before it answered".to_owned(),
    };
    let said = String::from_utf8_lossy(stderr);
    match said.lines().rev().find(|line| !line.trim().is_empty()) {
        Some(last) => format!("{how}: {}", last.trim()),
        None => how,
    }
}

#[cfg(test)]
mod fuzz;
