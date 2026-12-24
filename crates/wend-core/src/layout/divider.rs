use wend_term::{
    canvas::{Canvas, Sketch},
    frame::{CellPosition, Grapheme, Rect},
    theme::{Look, Tag},
};

use super::outline::Lines;

/// Draws a line over `rect`, to set apart what is above it from what is below. A rect of more
/// than one row gets the line on its first, and one of none gets nothing.
pub(crate) fn draw(rect: Rect, canvas: &mut Canvas<'_>) {
    if rect.area.rows == 0 {
        return;
    }
    let cell = Sketch {
        grapheme: Grapheme::from_char(Lines::of(canvas.border()).horizontal),
        look: Look {
            content: Tag::Border,
            ..Look::default()
        },
        ..Sketch::default()
    };
    for col in rect.col..rect.col + rect.area.cols {
        canvas.write(CellPosition::new(col, rect.row), cell);
    }
}
