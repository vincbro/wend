use crate::{frame::Grapheme, theme::Look};

/// What an element writes into a cell of the frame. It says what the cell is, with a `Look`,
/// and the `Canvas` it is written through gives it its colors from the theme and its layer.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sketch {
    pub grapheme: Grapheme,
    pub look: Look,
    /// Drawn by the wide grapheme to its left, so there is nothing to print. Printing
    /// into half of a wide grapheme makes the terminal blank all of it.
    pub covered: bool,
}
