//! The components wend's interface is built from. Each takes the data it shows and settings of its
//! own, and knows nothing of documents, language servers or the config files.

pub mod divider;
pub mod keys;
pub mod notifications;
pub mod outline;
pub mod text;
pub mod text_box;
pub mod window;

/// Runs the examples in the README as doctests, so they can't go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
