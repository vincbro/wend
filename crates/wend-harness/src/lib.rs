//! What wend asks of an agent CLI and what comes back, as plain data and a parser, with nothing
//! attached: no process, no pipe, no file.
//!
//! A [`Task`] goes in, and a [`Driver`] turns it into the [`Command`] to run. The frontend runs
//! it, and gives what the command prints to the driver's [`Parser`], which says what happened as
//! [`Event`]s. Every agent CLI has its own driver in a crate of its own, and this crate is what
//! they share, so what runs them can't tell one from another.
//!
//! What a task can ask for is what the agent CLIs have in common (a model, a reasoning effort,
//! extra instructions, a session to resume, a schema for the reply, how much it may do), and
//! each [`Feature`] a CLI lacks is something its driver says it doesn't support. Nothing here is
//! the name of one vendor's flag.

mod command;
mod driver;
mod error;
mod event;
mod feature;
mod lines;
mod task;

pub use command::Command;
pub use driver::{Driver, Exit, Parser};
pub use error::{Error, Result};
pub use event::{Event, Usage};
pub use feature::Feature;
pub use lines::Lines;
pub use task::{Access, Effort, Session, Task};

/// Runs the examples in the README as doctests, so they can't go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
