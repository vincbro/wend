use super::{Canvas, outline::Lines};
use crate::{
    frame::{Cell, CellPosition, Grapheme, Look, Rect},
    theme::Tag,
};

/// Draws a line over `rect`, to set apart what is above it from what is below. A rect of more
/// than one row gets the line on its first, and one of none gets nothing.
pub(crate) fn draw(rect: Rect, canvas: &mut Canvas<'_>) {
    if rect.area.rows == 0 {
        return;
    }
    let cell = Cell {
        grapheme: Grapheme::from_char(Lines::of(canvas.border()).horizontal),
        look: Look {
            content: Tag::Border,
            ..Look::default()
        },
        ..Cell::default()
    };
    for col in rect.col..rect.col + rect.area.cols {
        canvas.write(CellPosition::new(col, rect.row), cell);
    }
}
