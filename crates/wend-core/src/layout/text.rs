//! Text written straight to a canvas, for what is too small to be a text box.

use std::{iter, num::NonZeroU16, time::Duration};

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;
use wend_term::{
    canvas::{Canvas, Sketch},
    cover,
    frame::{CellPosition, Grapheme, Rect},
    number,
    theme::{Look, Tag},
};
use wend_ui::Loading;

/// Writes `text` on the row `row` of `rect` from its column `col`, up to the last grapheme that
/// fits whole. Returns the column after it.
pub(crate) fn write(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    row: u16,
    mut col: usize,
    text: &str,
    style: Look,
) -> usize {
    for symbol in text.graphemes(true) {
        let grapheme = Grapheme::from_bytes_iter(symbol.bytes());
        let width = grapheme.width();
        if col + width > rect.area.width() {
            break;
        }
        for offset in 0..width {
            // The cells a wide glyph reaches into are blanks it covers
            let cell = Sketch {
                grapheme: if offset == 0 {
                    grapheme
                } else {
                    Grapheme::from_char(' ')
                },
                look: style,
                covered: offset > 0,
            };
            let at = rect.col + number::exact::<usize, u16>(col + offset);
            canvas.write(CellPosition::new(at, rect.row + row), cell);
        }
        col += width;
    }
    col
}

/// A wait that covers what it is of with the spinner of `cover` once `delay` has passed.
pub(crate) fn loading(delay: Duration) -> Loading {
    let frames = u16::try_from(cover::FRAMES.len()).unwrap_or(u16::MAX);
    Loading::new(
        delay,
        cover::EACH,
        NonZeroU16::new(frames).unwrap_or(NonZeroU16::MIN),
    )
}

/// Covers `rect` with what says it is waited for: blank, with the spinner at `frame` and a word
/// at the middle of it. It is for an element that has nothing to show yet, or whose answer is on
/// its way, and the whole screen is the same with its own rect.
pub(crate) fn cover(canvas: &mut Canvas<'_>, rect: Rect, frame: usize) {
    let blank = Sketch {
        grapheme: Grapheme::from_char(' '),
        ..Sketch::default()
    };
    for row in rect.row..rect.row.saturating_add(rect.area.rows) {
        for col in rect.col..rect.col.saturating_add(rect.area.cols) {
            canvas.write(CellPosition::new(col, row), blank);
        }
    }
    let words = cover::cover(rect.area, frame);
    write(
        canvas,
        rect,
        words.row,
        usize::from(words.col),
        &words.text,
        Look::from(Tag::Plain),
    );
}

/// Cuts `text` into lines of at most `cols` columns, at its line breaks and otherwise at the
/// last space that fits, or inside a word that is too long. A grapheme wider than `cols` is
/// left out.
pub(crate) fn lines(text: &str, cols: usize) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    iter::from_fn(move || {
        let (line, after) = first_line(rest?, cols);
        rest = Some(after).filter(|after| !after.is_empty());
        Some(line)
    })
}

/// The first line of `text` as `lines` cuts it, and what is left.
fn first_line(text: &str, cols: usize) -> (&str, &str) {
    let mut width = 0;
    let mut space = None;
    for (at, grapheme) in text.grapheme_indices(true) {
        let after = at + grapheme.len();
        if grapheme.ends_with('\n') {
            return (&text[..at], &text[after..]);
        }
        width += grapheme.width();
        if width <= cols {
            space = if grapheme == " " { Some(at) } else { space };
            continue;
        }
        return match space {
            _ if grapheme == " " => (&text[..at], &text[after..]),
            Some(space) => (&text[..space], &text[space + 1..]),
            None if at > 0 => (&text[..at], &text[at..]),
            None => ("", &text[after..]),
        };
    }
    (text, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_wraps_at_spaces_and_inside_a_word_that_is_too_long() {
        let cut = |text, cols| lines(text, cols).collect::<Vec<_>>();

        assert_eq!(cut("ab cd ef", 5), ["ab cd", "ef"]);
        assert_eq!(cut("abcdefg hi", 3), ["abc", "def", "g", "hi"]);
        assert_eq!(cut("a\nb", 5), ["a", "b"]);
        assert_eq!(cut("漢a", 1), ["", "a"], "too wide for any line");
    }
}
