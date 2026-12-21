//! Append-only `events.jsonl` encoding, crash-safe replay, and derived `state.md` rendering.

use std::{collections::HashSet, fmt::Write as _};

use serde::{Deserialize, Serialize};

use crate::{Event, Status, SubagentState};

/// One line in a run's append-only `events.jsonl` log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoggedEvent {
    pub timestamp_ms: u64,
    pub event: Event,
}

/// Encodes one [`LoggedEvent`] as a single JSON line ending with `\n`.
///
/// # Panics
///
/// Never panics for valid [`LoggedEvent`] values; `expect` guards the serialization invariant.
#[must_use]
pub fn format_event_line(entry: &LoggedEvent) -> String {
    let mut line = serde_json::to_string(entry).expect("LoggedEvent is always serializable");
    line.push('\n');
    line
}

/// Replays an `events.jsonl` file. Empty lines and a truncated final line (for example after a
/// crash mid-write) are skipped so recovery never fails on a partial tail.
#[must_use]
pub fn parse_events_jsonl(text: &str) -> Vec<LoggedEvent> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| serde_json::from_str::<LoggedEvent>(line).ok())
        .collect()
}

/// Renders a compact `state.md` hydration view from a run's append-only event log.
#[must_use]
pub fn render_state_md(title: &str, events: &[LoggedEvent]) -> String {
    let mut session: Option<&str> = None;
    let mut status = Status::Running;
    let mut reply = String::new();
    let mut tool_count = 0usize;
    let mut failed_tools = 0usize;
    let mut active_subagents = HashSet::new();

    for entry in events {
        match &entry.event {
            Event::Started { session: id } => session = Some(id),
            Event::Text(text) => reply.push_str(text),
            Event::Tool { .. } => tool_count += 1,
            Event::ToolResult { is_error: true, .. } => failed_tools += 1,
            Event::Subagent {
                id,
                state: SubagentState::Running | SubagentState::NeedsInput,
                ..
            } => {
                active_subagents.insert(&**id);
            }
            Event::Subagent {
                id,
                state: SubagentState::Idle,
                ..
            } => {
                active_subagents.remove(&**id);
            }
            Event::Finished { reply: final_reply } => {
                reply = final_reply.to_string();
                status = Status::Finished;
            }
            Event::Failed(why) => status = Status::Failed(why.clone()),
            Event::Thinking(_)
            | Event::ToolResult {
                is_error: false, ..
            }
            | Event::NeedsInput(_)
            | Event::Usage(_) => {}
        }
    }

    let mut out = String::new();
    let _ = writeln!(out, "# {title}\n");
    let status_label = match &status {
        Status::Running => "running",
        Status::Finished => "finished",
        Status::Failed(_) => "failed",
    };
    let _ = writeln!(out, "- **Status:** {status_label}");
    if let Some(session_id) = session {
        let _ = writeln!(out, "- **Session:** `{session_id}`");
    }
    let _ = writeln!(out, "- **Events:** {}", events.len());
    let _ = writeln!(out, "- **Tools:** {tool_count} ({failed_tools} failed)");
    if !active_subagents.is_empty() {
        let _ = writeln!(out, "- **Active subagents:** {}", active_subagents.len());
    }
    if let Status::Failed(why) = &status {
        let _ = writeln!(out, "- **Error:** {why}");
    }
    if !reply.trim().is_empty() {
        let _ = writeln!(out, "\n## Latest output\n\n{}", reply.trim());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_log_round_trips_and_ignores_truncated_tail() {
        let first = LoggedEvent {
            timestamp_ms: 100,
            event: Event::Started {
                session: "s1".into(),
            },
        };
        let second = LoggedEvent {
            timestamp_ms: 200,
            event: Event::Text("hello".into()),
        };
        let mut raw = format_event_line(&first);
        raw.push_str(&format_event_line(&second));
        raw.push_str("{\"timestamp_ms\":300,\"event\":{\"type\":\"te");

        let parsed = parse_events_jsonl(&raw);
        assert_eq!(parsed, [first, second]);
    }

    #[test]
    fn state_md_summarizes_status_session_tools_and_output() {
        let events = [
            LoggedEvent {
                timestamp_ms: 1,
                event: Event::Started {
                    session: "sess-9".into(),
                },
            },
            LoggedEvent {
                timestamp_ms: 2,
                event: Event::Tool {
                    id: "t1".into(),
                    name: "Read".into(),
                    input: "{}".into(),
                },
            },
            LoggedEvent {
                timestamp_ms: 3,
                event: Event::Finished {
                    reply: "All done.".into(),
                },
            },
        ];

        let state = render_state_md("Task 1", &events);
        assert!(state.contains("# Task 1"));
        assert!(state.contains("**Status:** finished"));
        assert!(state.contains("**Session:** `sess-9`"));
        assert!(state.contains("**Tools:** 1 (0 failed)"));
        assert!(state.contains("All done."));
    }

    #[test]
    fn state_md_counts_unique_active_subagents_across_transitions() {
        let events = [
            LoggedEvent {
                timestamp_ms: 1,
                event: Event::Subagent {
                    id: "s1".into(),
                    title: Some("Worker".into()),
                    state: SubagentState::Running,
                },
            },
            LoggedEvent {
                timestamp_ms: 2,
                event: Event::Subagent {
                    id: "s1".into(),
                    title: None,
                    state: SubagentState::NeedsInput,
                },
            },
            LoggedEvent {
                timestamp_ms: 3,
                event: Event::Subagent {
                    id: "s1".into(),
                    title: None,
                    state: SubagentState::Running,
                },
            },
            LoggedEvent {
                timestamp_ms: 4,
                event: Event::Subagent {
                    id: "s1".into(),
                    title: None,
                    state: SubagentState::Idle,
                },
            },
        ];

        let state = render_state_md("Task 2", &events);
        assert!(
            !state.contains("Active subagents"),
            "s1 returned to Idle, so zero subagents remain active"
        );
    }
}
