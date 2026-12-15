//! The terminal side of wend: a frame of cells that an editor draws into, and the drawing of it
//! to a terminal, which writes only the cells that changed since the last frame.
//!
//! It knows nothing of the editor: a cell holds a [`style::Style`] and nothing else about how it
//! looks.

pub mod event;
pub mod frame;
pub mod number;
pub mod screen;
pub mod style;
