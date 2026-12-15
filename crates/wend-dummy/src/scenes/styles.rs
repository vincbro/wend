//! What a cell can be drawn with, one of each: colors, modifiers, kinds of underline, the lines
//! round a box, and glyphs of other widths.

use wend_term::{
    frame::{Area, Rect},
    style::{Color, Modifiers, Style, Underline},
};

use crate::{
    paint::{Border, Painter},
    palette,
    scene::Scene,
};

pub(crate) struct Styles;

impl Scene for Styles {
    fn name(&self) -> &'static str {
        "styles"
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Rect) {
        let left = area.col + 2;
        let mut row = area.row + 1;
        painter.text(left, row, "colors", palette::TITLE);
        row += 1;
        gradient(painter, left, row, area.area.cols.saturating_sub(4).min(64));
        row += 2;

        painter.text(left, row, "modifiers", palette::TITLE);
        row += 1;
        let mut col = left;
        for (name, modifier) in [
            ("bold", Modifiers::BOLD),
            ("dim", Modifiers::DIM),
            ("italic", Modifiers::ITALIC),
            ("underline", Modifiers::UNDERLINE),
            ("struck", Modifiers::STRIKETHROUGH),
        ] {
            let style = Style {
                modifiers: modifier,
                ..Style::NONE
            };
            col = painter.text(col, row, name, style) + 2;
        }
        row += 2;

        painter.text(left, row, "underlines", palette::TITLE);
        row += 1;
        let mut col = left;
        for (name, kind) in [
            ("line", Underline::Line),
            ("double", Underline::Double),
            ("curly", Underline::Curly),
            ("dotted", Underline::Dotted),
            ("dashed", Underline::Dashed),
        ] {
            let style = Style {
                underline: Some(kind),
                underline_color: Some(Color::rgb(224, 108, 117)),
                ..Style::NONE
            };
            col = painter.text(col, row, name, style) + 2;
        }
        row += 2;

        painter.text(left, row, "borders", palette::TITLE);
        row += 1;
        let mut col = left;
        for border in [
            Border::Rounded,
            Border::Square,
            Border::Double,
            Border::Thick,
        ] {
            painter.boxed(
                Rect::new(col, row, Area::new(9, 3)),
                border,
                palette::BORDER,
                "",
            );
            col += 11;
        }
        row += 4;

        painter.text(left, row, "widths", palette::TITLE);
        row += 1;
        painter.text(
            left,
            row,
            "narrow, wide 漢字, combined é, symbols ✓ ● ↩",
            Style::NONE,
        );
    }
}

/// A row of `cols` cells that go from one color to another, a background to each.
fn gradient(painter: &mut Painter<'_>, col: u16, row: u16, cols: u16) {
    for step in 0..cols {
        let level = u8::try_from(u32::from(step) * 255 / u32::from(cols.max(2) - 1)).unwrap_or(255);
        let style = Style {
            background: Some(Color::rgb(level, 90, 255 - level)),
            ..Style::NONE
        };
        painter.raw(col + step, row, " ", style);
    }
}
