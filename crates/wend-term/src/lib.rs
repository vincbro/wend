//! The terminal side of wend: a frame of cells that an editor draws into, and the drawing of it
//! to a terminal, which writes only the cells that changed since the last frame.
//!
//! It knows nothing of the editor: a cell holds a [`style::Style`] and nothing else about how it
//! looks.

pub mod cover;
pub mod event;
pub mod frame;
pub mod number;
pub mod screen;
pub mod style;
pub mod units;

/// Runs the examples in the README as doctests, so they can't go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
