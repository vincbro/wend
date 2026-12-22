//! The core of the wend text editor: buffers, editing and state, with no
//! terminal attached. The terminal frontend is the `wend` crate, in
//! `crates/wend-cli`.

// So the helper that tests share can say `wend_core::` as an outside crate does
#[cfg(test)]
extern crate self as wend_core;

pub mod actions;
pub mod buffer;
pub mod completion;
pub mod config;
pub mod diagnostics;
pub mod editor;
mod file_path;
pub use file_path::FilePath;
pub mod frame;
pub(crate) mod harness;
mod highlighted;
pub mod input;
pub mod layout;
mod markdown;
pub mod output;
mod overlay;
pub mod places;
pub mod scratch;
pub mod server;
pub mod syntax;
pub mod text;
pub mod text_box;
pub mod theme;

/// The text of a buffer, which an `Output::Save` carries, so a frontend names it from here and
/// its version can't differ from the core's.
pub use crop::Rope;

/// The Rust grammar of the tests, read from the cache, the same helper the integration tests
/// and the benches use.
#[cfg(test)]
#[path = "../tests/support/grammar.rs"]
pub(crate) mod test_grammar;

/// A theme that tells the layers of a cell apart, so the tests can read what an element said.
#[cfg(test)]
#[path = "../tests/support/probe.rs"]
pub(crate) mod probe;

/// Runs the examples in the README as doctests, so they can't go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
