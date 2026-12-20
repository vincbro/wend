//! The system that runs wend's agents: which runs there are, what each of them did, and what the
//! frontend is to start. It runs nothing: a frontend gives it what happened (an [`Event`] from
//! the [`wend_harness::Parser`] of a run) and does what it asks (an [`Effect`]).
//!
//! This is the first of it: runs that start, stream and end. What decides *which* runs to start
//! (epics, tasks, review) comes on top of this, and asks the same way.
//!
//! [`Event`]: wend_harness::Event

mod orchestra;
mod run;

pub use orchestra::{Effect, Orchestra};
pub use run::{Run, RunId, Status, ToolCall, ToolOutput};

/// Runs the examples in the README as doctests, so they can't go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
