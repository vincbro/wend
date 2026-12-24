//! Where elements draw on the frame. An `Element` is handed the rect its owner worked out and
//! draws in it; owners work rects out with `wend-ui`'s `Layout`.

pub(crate) mod divider;
mod outline;
pub(crate) use outline::draw_outline;
pub(crate) mod text;
