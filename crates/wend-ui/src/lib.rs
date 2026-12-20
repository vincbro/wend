//! The layout and motion of wend's interface, in units and with no idea of a terminal.
//!
//! Everything here is a number of units, a [`Fixed`] with a fraction, and what it hands out is a
//! [`Rect`] of units. [`snap`] turns a rect into whole steps of a grid, as many units to a step as
//! the consumer says: for a terminal that is one unit to a cell, for a window it could be a
//! pixel. Drawing code is only given a rect to fill.
//!
//! A [`Layout`] puts boxes in a rect, by how each says it is sized: [`Size::Fixed`] to a size,
//! [`Size::Fit`] to what is in it, [`Size::Shrink`] to what is in it or less when there isn't room,
//! [`Size::Grow`] to what is left and [`Size::Percent`] to a share of the box it is in. It is built
//! each time, into memory it keeps, and solved in passes. A box can also [`Float`] out of the flow,
//! placed against a box, another float, or a rect that only the consumer knows and tells through
//! [`Source`].
//!
//! A [`Stack`] of layers takes a key from the top down until a layer consumes it, a layer can be
//! modal, and one can close on escape. A [`Focus`] says which box of a layer has its keys, and
//! goes through them in the order Tab does.
//!
//! A [`Loading`] is the wait for something, which shows a cover after a short while and spins it.
//! What the cover is drawn over, an element or the whole screen, is for the consumer.
//!
//! [`Changes`] takes which boxes are dirty and says which have to be drawn, onto a frame that
//! still holds the one before.
//!
//! Time is a step. An [`Animator`] is told the time since the run began, [`Animator::step`], and
//! says when it would next like to be, if anything is still moving. What it shows at a time is
//! worked out from when its motion began, so a step that comes later than the one it asked for
//! shows the state at that time and one that comes early does no harm.

mod animator;
mod changes;
mod easing;
mod fixed;
mod float;
mod focus;
mod id;
mod layer;
mod layout;
mod loading;
mod rect;
mod tween;

pub use animator::{Animator, MIN_GAP};
pub use changes::Changes;
pub use easing::Easing;
pub use fixed::Fixed;
pub use float::{Float, Side};
pub use focus::Focus;
pub use id::Id;
pub use layer::{Handled, Layer, Press, Stack};
pub use layout::{Align, Direction, Insets, Layout, Placed, Size, Source, Spec, Target};
pub use loading::Loading;
pub use rect::{Rect, Snapped, snap};
pub use tween::Tween;

/// Runs the examples in the README as doctests, so they can't go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
