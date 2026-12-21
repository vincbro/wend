//! Sans-IO agent harness for wend: the bidirectional [`Protocol`] contract, the [`Acp`] driver
//! (`agy` and `opencode` over `agent-client-protocol-schema`), and the [`Orchestra`] that tracks
//! runs and emits [`Effect`]s.
//!
//! Nothing here spawns a process, reads a pipe or touches a file: the frontend does all I/O, so
//! every protocol transition and orchestra decision can be tested deterministically from recorded
//! bytes.

mod acp;
mod command;
mod driver;
mod error;
mod event;
mod feature;
mod lines;
mod log;
mod models;
mod orchestra;
mod run;
mod store;
mod task;

pub use acp::{Acp, AcpModelProbe, ProbeOutcome};
pub use command::Command;
pub use driver::{Driver, Exit, McpServer, Protocol};
pub use error::{Error, Result};
pub use event::{
    Choice, Event, InputKind, InputOption, InputRequest, OptionKind, Reply, SubagentState, Usage,
};
pub use feature::Feature;
pub use lines::Lines;
pub use log::{LoggedEvent, format_event_line, parse_events_jsonl, render_state_md};
pub use models::{
    ModelGroup, RawModelOption, ReasoningVariant, encode_model_override, group_models,
    split_model_override,
};
pub use orchestra::{Effect, Orchestra, PermissionPolicy, WEND_MCP_TOOLS, is_wend_mcp_tool};
pub use run::{Run, RunId, Status, Subagent, ToolCall, ToolOutput};
pub use store::{
    InboxItem, InboxOwner, InboxStatus, ModelOverrides, ModelTier, OrchestraFlow, ProjectRecord,
    RunnerUsage, StorePaths, TaskRecord, TaskStatus, WorktreeRecord, can_dispatch, from_toml,
    should_spawn_inbox_reader, to_toml, unblocked_ready_tasks,
};
pub use task::{Access, Effort, Session, Task};

/// Runs the examples in the README as doctests, so they can't go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
