//! What the tests of everything that draws into a frame share, behind the `testing` feature: the
//! theme of the [`probe`], which tells the layers of a cell apart, and the strategies for the
//! sizes and the text a frame is drawn with.

use proptest::{collection, prelude::*};

use crate::frame::{Area, Rect};

pub mod probe;

/// Text made of the pieces that break naive code: wide, zero-width and combining glyphs,
/// tabs, both line breaks and empty lines.
pub fn text() -> impl Strategy<Value = String> {
    let pieces = prop::sample::select(vec![
        "a",
        "b",
        " ",
        "\t",
        "\n",
        "\r\n",
        "\n\n",
        "é",
        "e\u{301}",
        "漢",
        "🦀",
        "👨‍👩‍👧",
        "\u{200b}",
        "word_word",
        "a line long enough to wrap around a narrow view, more than once",
    ]);
    collection::vec(pieces, 0..40).prop_map(|pieces| pieces.concat())
}

/// From no cells at all to wider than the text ever gets.
pub fn rect() -> impl Strategy<Value = Rect> {
    (0..=150u16, 0..=12u16).prop_map(|(cols, rows)| Rect::new(0, 0, Area::new(cols, rows)))
}

/// Any size a terminal reports, from no cells at all to a big one.
pub fn area() -> impl Strategy<Value = Area> {
    (0..=150u16, 0..=40u16).prop_map(|(cols, rows)| Area::new(cols, rows))
}
