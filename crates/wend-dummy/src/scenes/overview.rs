//! Everything the editor draws, on one screen and as simply as it can be: text with a gutter,
//! highlights, a selection and a cursor, a line that has something wrong with it, a status bar,
//! a float over the text and a message. It is not faithful to the editor, it shows each thing.

use wend_term::{
    frame::{Area, CellPosition, Rect},
    style::Style,
};

use crate::{
    paint::{Border, Painter, centered},
    palette,
    scene::Scene,
};

pub(crate) struct Overview;

/// A line of text as spans: each is some words and how they look.
type Line = &'static [(&'static str, Style)];

const PLAIN: Style = Style::NONE;

const LINES: [Line; 7] = [
    &[(
        "// highlights are colors by what the text is",
        palette::COMMENT,
    )],
    &[
        ("fn", palette::KEYWORD),
        (" ", PLAIN),
        ("main", palette::FUNCTION),
        ("() {", PLAIN),
    ],
    &[
        ("    ", PLAIN),
        ("let", palette::KEYWORD),
        (" name = ", PLAIN),
        ("\"wend\"", palette::STRING),
        (";", PLAIN),
    ],
    &[
        ("    ", PLAIN),
        ("println!", palette::MACRO),
        ("(", PLAIN),
        ("\"hello, {name}\"", palette::STRING),
        (");", PLAIN),
    ],
    &[
        ("    ", PLAIN),
        ("let", palette::KEYWORD),
        (" count = ", PLAIN),
        ("3", palette::NUMBER),
        (" + oops;", PLAIN),
    ],
    &[("}", PLAIN)],
    &[],
];

/// The row of the line the cursor is on.
const CURRENT: usize = 3;
/// The columns of the word that is selected on it, and the one the cursor is in.
const SELECTED: (u16, u16) = (13, 18);
const CURSOR: u16 = 17;
/// The columns of what is wrong on the line after it.
const WRONG: (u16, u16) = (19, 23);

const GUTTER: u16 = 4;

impl Scene for Overview {
    fn name(&self) -> &'static str {
        "overview"
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Rect) {
        let (status, rest) = area.split_bottom(1);
        let (gutter, text) = rest.split_left(GUTTER);
        draw_lines(painter, gutter, text);
        draw_status(painter, status);
        draw_message(painter, rest);
        draw_search(painter, rest);
    }
}

/// The numbers, the text, and what sits over the text: the line, the selection, the cursor and
/// what is wrong.
fn draw_lines(painter: &mut Painter<'_>, gutter: Rect, text: Rect) {
    for (index, line) in LINES.iter().enumerate() {
        let Ok(row) = u16::try_from(index) else {
            return;
        };
        if row >= text.area.rows {
            return;
        }
        let (number, style) = if index == CURRENT {
            (format!("{:>3} ", index + 1), palette::CURRENT_LINE_NUMBER)
        } else {
            (
                format!("{:>3} ", index.abs_diff(CURRENT)),
                palette::LINE_NUMBER,
            )
        };
        painter.text(gutter.col, gutter.row + row, &number, style);
        let mut col = text.col;
        for (words, style) in *line {
            col = painter.text(col, text.row + row, words, *style);
        }
    }
    let at = |cols: (u16, u16), row: usize| {
        let row = u16::try_from(row).unwrap_or(u16::MAX);
        Rect::new(
            text.col.saturating_add(cols.0),
            text.row.saturating_add(row),
            Area::new(cols.1 - cols.0, 1),
        )
    };
    // The current line over the text, then the selection over it, then the cursor over both
    let line = Rect::new(
        text.col,
        text.row.saturating_add(u16::try_from(CURRENT).unwrap_or(0)),
        Area::new(text.area.cols, 1),
    );
    painter.restyle(line, palette::CURRENT_LINE);
    painter.restyle(at(SELECTED, CURRENT), palette::SELECTION);
    painter.restyle_cell(
        CellPosition::new(text.col.saturating_add(CURSOR), line.row),
        palette::CURSOR,
    );
    painter.restyle(at(WRONG, 4), palette::underlined(palette::ERROR));
    // What is wrong, said after the end of its line
    let end = text.col.saturating_add(26);
    painter.text(
        end,
        text.row.saturating_add(4),
        "● cannot find value `oops`",
        palette::ERROR,
    );
}

/// The row at the bottom: the mode, the name of the file, and facts on the right.
fn draw_status(painter: &mut Painter<'_>, status: Rect) {
    painter.fill(status, palette::STATUS);
    painter.text(status.col, status.row, " NOR ", palette::STATUS_NORMAL);
    let name = "src/main.rs ●";
    let middle = status
        .area
        .cols
        .saturating_sub(u16::try_from(name.chars().count()).unwrap_or(0))
        / 2;
    painter.text(status.col + middle, status.row, name, palette::STATUS);
    let facts = "1 E  rust-analyzer  rust  4:18  7";
    let width = u16::try_from(facts.chars().count()).unwrap_or(0);
    let col = (status.col + status.area.cols).saturating_sub(width + 1);
    painter.text(col, status.row, facts, palette::STATUS);
}

/// A message in a box against the top right.
fn draw_message(painter: &mut Painter<'_>, rest: Rect) {
    let cols = 30.min(rest.area.cols);
    let block = Rect::new(
        rest.col + rest.area.cols - cols,
        rest.row,
        Area::new(cols, 3),
    );
    painter.boxed(block, Border::Rounded, palette::WARNING, "");
    painter.text(
        block.col + 2,
        block.row + 1,
        "saved src/main.rs",
        palette::WARNING,
    );
}

/// A float over the text, centered, with a prompt and a few choices.
fn draw_search(painter: &mut Painter<'_>, rest: Rect) {
    let block = centered(rest, 40, 7);
    painter.boxed(block, Border::Rounded, palette::BORDER, "search");
    painter.text(block.col + 2, block.row + 1, "> mai", palette::PLAIN);
    painter.text(block.col + 7, block.row + 1, "▏", palette::DIM);
    let choices = [
        "src/main.rs:2      fn main() {",
        "src/main.rs:4      println!(…)",
        "src/lib.rs:11      // main loop",
    ];
    for (offset, choice) in (3..).zip(choices) {
        let row = block.row + offset;
        painter.text(block.col + 2, row, choice, Style::NONE);
        if offset == 3 {
            let line = Rect::new(
                block.col + 1,
                row,
                Area::new(block.area.cols.saturating_sub(2), 1),
            );
            painter.restyle(line, palette::CHOSEN);
        }
    }
}
