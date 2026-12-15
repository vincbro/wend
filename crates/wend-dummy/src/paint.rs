//! What every scene draws with: text, fills and outlines on a frame, clipped to the frame so a
//! scene can't draw outside it however small the terminal is.

use wend_term::{
    frame::{Area, Cell, CellPosition, Frame, Grapheme, Rect},
    style::Style,
};

use crate::palette;

/// How the lines around a floating box are drawn, as the editor's `border` setting has them.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Border {
    Rounded,
    Square,
    Double,
    Thick,
}

impl Border {
    /// The corners from the top left clockwise, then the sides across and down.
    const fn glyphs(self) -> [&'static str; 6] {
        match self {
            Self::Rounded => ["╭", "╮", "╯", "╰", "─", "│"],
            Self::Square => ["┌", "┐", "┘", "└", "─", "│"],
            Self::Double => ["╔", "╗", "╝", "╚", "═", "║"],
            Self::Thick => ["┏", "┓", "┛", "┗", "━", "┃"],
        }
    }
}

/// A frame to draw on.
#[derive(Debug)]
pub(crate) struct Painter<'frame> {
    frame: &'frame mut Frame,
}

impl<'frame> Painter<'frame> {
    pub(crate) fn new(frame: &'frame mut Frame) -> Self {
        Self { frame }
    }

    /// Writes `text` at `col` and `row`, a glyph to a cell and two for a wide one, over the plain
    /// style. What doesn't fit is left out. Returns the column after it.
    pub(crate) fn text(&mut self, col: u16, row: u16, text: &str, style: Style) -> u16 {
        let style = palette::PLAIN.over(style);
        self.raw(col, row, text, style)
    }

    /// Writes `text` in exactly `style`, for what is drawn over a cell that already has a style.
    pub(crate) fn raw(&mut self, col: u16, row: u16, text: &str, style: Style) -> u16 {
        let Area { cols, rows } = self.frame.area();
        let mut col = col;
        for glyph in text.chars() {
            let grapheme = Grapheme::from_char(glyph);
            let width = u16::try_from(grapheme.width()).unwrap_or(1);
            if row >= rows || col.saturating_add(width) > cols {
                break;
            }
            self.write(CellPosition::new(col, row), grapheme, style, false);
            if width == 2 {
                self.write(
                    CellPosition::new(col + 1, row),
                    Grapheme::blank(),
                    style,
                    true,
                );
            }
            col += width;
        }
        col
    }

    /// Changes the style of the cells of `rect` that are in the frame to `style` laid over what
    /// they have, and keeps their text.
    pub(crate) fn restyle(&mut self, rect: Rect, style: Style) {
        for row in rect.row..rect.row.saturating_add(rect.area.rows) {
            for col in rect.col..rect.col.saturating_add(rect.area.cols) {
                self.restyle_cell(CellPosition::new(col, row), style);
            }
        }
    }

    /// Lays `style` over the cell at `at`, if there is one.
    pub(crate) fn restyle_cell(&mut self, at: CellPosition, style: Style) {
        let Area { cols, rows } = self.frame.area();
        if at.col >= cols || at.row >= rows {
            return;
        }
        let mut cell = *self.frame.get(at);
        cell.style = cell.style.over(style);
        self.frame.write(at, cell);
    }

    /// Writes `lines` one under the other in `inside`, and cuts what doesn't fit.
    pub(crate) fn lines(&mut self, inside: Rect, lines: &[&str]) {
        let rows = usize::from(inside.area.rows);
        for (offset, line) in (0..).zip(lines.iter().take(rows)) {
            let text = clipped(line, inside.area.cols);
            self.text(inside.col, inside.row + offset, &text, palette::PLAIN);
        }
    }

    /// Copies every cell of `from` onto this frame with its top left corner at that of `at`.
    /// What falls outside of the frame is left out.
    pub(crate) fn blit(&mut self, from: &Frame, at: Rect) {
        let Area { cols, rows } = self.frame.area();
        for (pos, cell) in from.iter() {
            let (col, row) = (
                at.col.saturating_add(pos.col),
                at.row.saturating_add(pos.row),
            );
            if col < cols && row < rows {
                self.frame.write(CellPosition::new(col, row), *cell);
            }
        }
    }

    /// Blanks the cells of `rect` in `style` laid over the plain one.
    pub(crate) fn fill(&mut self, rect: Rect, style: Style) {
        let blanks = " ".repeat(usize::from(rect.area.cols));
        for row in rect.row..rect.row.saturating_add(rect.area.rows) {
            self.text(rect.col, row, &blanks, style);
        }
    }

    /// Draws a box: the blanked inside, and the lines around it with `title` in the top one.
    pub(crate) fn boxed(&mut self, rect: Rect, border: Border, style: Style, title: &str) {
        let Area { cols, rows } = rect.area;
        if cols < 2 || rows < 2 {
            return;
        }
        self.fill(rect, Style::NONE);
        let [top_left, top_right, bottom_right, bottom_left, across, down] = border.glyphs();
        let (right, bottom) = (rect.col + cols - 1, rect.row + rows - 1);
        for col in rect.col + 1..right {
            self.text(col, rect.row, across, style);
            self.text(col, bottom, across, style);
        }
        for row in rect.row + 1..bottom {
            self.text(rect.col, row, down, style);
            self.text(right, row, down, style);
        }
        self.text(rect.col, rect.row, top_left, style);
        self.text(right, rect.row, top_right, style);
        self.text(right, bottom, bottom_right, style);
        self.text(rect.col, bottom, bottom_left, style);
        if !title.is_empty() && cols > 6 {
            let room = usize::from(cols - 6);
            let shown: String = title.chars().take(room).collect();
            self.text(
                rect.col + 2,
                rect.row,
                &format!(" {shown} "),
                palette::TITLE,
            );
        }
    }

    fn write(&mut self, at: CellPosition, grapheme: Grapheme, style: Style, covered: bool) {
        self.frame.write(
            at,
            Cell {
                grapheme,
                style,
                covered,
                ..Cell::default()
            },
        );
    }
}

/// The most of `text` that fits in `cols` cells.
pub(crate) fn clipped(text: &str, cols: u16) -> String {
    text.chars().take(usize::from(cols)).collect()
}

/// A rect of `cols` by `rows` cells centered in `within`, or all of it where it is smaller.
pub(crate) fn centered(within: Rect, cols: u16, rows: u16) -> Rect {
    let cols = cols.min(within.area.cols);
    let rows = rows.min(within.area.rows);
    Rect::new(
        within.col + (within.area.cols - cols) / 2,
        within.row + (within.area.rows - rows) / 2,
        Area::new(cols, rows),
    )
}
