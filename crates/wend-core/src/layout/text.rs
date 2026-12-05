//! Text written straight to a canvas, for what is too small to be a text box.

use unicode_segmentation::UnicodeSegmentation;

use super::Canvas;
use crate::{
    frame::{Cell, CellPosition, Grapheme, Rect, Style},
    number,
};

/// Writes `text` on the row `row` of `rect` from its column `col`, up to the last grapheme that
/// fits whole. Returns the column after it.
pub(crate) fn write(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    row: u16,
    mut col: usize,
    text: &str,
    style: Style,
) -> usize {
    for symbol in text.graphemes(true) {
        let grapheme = Grapheme::from_bytes_iter(symbol.bytes());
        let width = grapheme.width();
        if col + width > rect.area.width() {
            break;
        }
        for offset in 0..width {
            // The cells a wide glyph reaches into are blanks it covers
            let cell = Cell {
                grapheme: if offset == 0 {
                    grapheme
                } else {
                    Grapheme::from_char(' ')
                },
                style,
                covered: offset > 0,
                ..Cell::default()
            };
            let at = rect.col + number::exact::<usize, u16>(col + offset);
            canvas.write(CellPosition::new(at, rect.row + row), cell);
        }
        col += width;
    }
    col
}
