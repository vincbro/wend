//! Where elements draw on the frame. An `Element` is handed the rect its owner worked out and
//! draws in it; owners work rects out with `wend-ui`'s `Layout`.

mod canvas;
pub use canvas::Canvas;
pub(crate) mod divider;
mod element;
pub use element::Element;
mod outline;
pub(crate) use outline::draw_outline;
pub(crate) mod text;
