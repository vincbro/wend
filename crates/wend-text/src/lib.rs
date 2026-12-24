//! The text of wend's text boxes: a rope with its clean copy, a selection, motions, edits, the
//! wrap and the drawing of it, with no keys, no config and no language.

mod action;
pub use action::TextAction;
pub mod buffer;
mod mode;
pub use mode::Mode;
pub mod text;

/// Runs the examples in the README as doctests, so they can't go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
