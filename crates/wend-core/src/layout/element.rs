use super::Canvas;
use crate::frame::Rect;

/// Something that draws into the frame, in the rect its owner gives it.
///
/// An element keeps its own children, if it has any, and draws each with `Canvas::child`.
pub trait Element {
    /// How many rows it needs `cols` columns wide, at most `max`. It is only asked of an element
    /// sized by its content, or held by one that is, and one that doesn't say takes all.
    fn rows(&mut self, _cols: u16, max: u16) -> u16 {
        max
    }

    /// Whether it, or what it shows, changed since it was last drawn. One that is hidden is
    /// for whoever hid it to tell of.
    fn is_dirty(&self) -> bool;

    /// Draws into `rect`, which its owner worked out.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>);
}
