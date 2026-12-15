use crate::{
    config::Border,
    frame::{Area, Cell, CellPosition, Content, Grapheme, Look, Rect},
    layout::{Canvas, Element, Layout},
};

/// Holds another element on a blank background inside a border, wherever `layout` puts it.
///
/// The blank background is what stops the cells below a floating pane from showing through
/// it. The element inside is given the space within the border and places itself in that
/// the way it would anywhere else.
#[derive(Debug, Clone)]
pub struct Pane<Inner> {
    layout: Layout,
    inner: Inner,
}

impl<Inner: Element> Pane<Inner> {
    /// How many cells the border takes on each side, so a pane around `n` rows is `n` plus twice
    /// this tall.
    pub const BORDER: u16 = 1;

    #[must_use]
    pub fn new(layout: Layout, inner: Inner) -> Self {
        Self { layout, inner }
    }

    #[must_use]
    pub fn inner(&self) -> &Inner {
        &self.inner
    }

    #[must_use]
    pub fn inner_mut(&mut self) -> &mut Inner {
        &mut self.inner
    }
}

impl<Inner: Element> Element for Pane<Inner> {
    fn is_dirty(&self) -> bool {
        self.inner.is_dirty()
    }

    fn layout(&self) -> Layout {
        self.layout
    }

    /// The rows of what it holds and of the border around it.
    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let border = 2 * Self::BORDER;
        let inner = self
            .inner
            .rows(cols.saturating_sub(border), max.saturating_sub(border));
        inner.saturating_add(border).min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        draw_outline(rect, Content::Border, canvas);
        canvas.child(&mut self.inner, rect.inset(Self::BORDER));
    }
}

/// The characters a border is drawn with.
pub(super) struct Lines {
    pub(super) top_left: char,
    pub(super) top_right: char,
    pub(super) bottom_left: char,
    pub(super) bottom_right: char,
    pub(super) horizontal: char,
    pub(super) vertical: char,
}

impl Lines {
    pub(super) fn of(border: Border) -> Self {
        let [
            top_left,
            top_right,
            bottom_left,
            bottom_right,
            horizontal,
            vertical,
        ] = match border {
            Border::Rounded => ['╭', '╮', '╰', '╯', '─', '│'],
            Border::Square => ['┌', '┐', '└', '┘', '─', '│'],
            Border::Double => ['╔', '╗', '╚', '╝', '═', '║'],
            Border::Thick => ['┏', '┓', '┗', '┛', '━', '┃'],
        };
        Self {
            top_left,
            top_right,
            bottom_left,
            bottom_right,
            horizontal,
            vertical,
        }
    }
}

/// Blanks `rect` and draws a border around the edge of it as `content`, in the style of
/// `canvas`.
pub(crate) fn draw_outline(rect: Rect, content: Content, canvas: &mut Canvas<'_>) {
    let lines = Lines::of(canvas.border());
    for row in 0..rect.area.rows {
        let Some(cell_row) = rect.row.checked_add(row) else {
            break;
        };
        for col in 0..rect.area.cols {
            let Some(cell_col) = rect.col.checked_add(col) else {
                break;
            };
            let pos = CellPosition::new(cell_col, cell_row);
            canvas.write(
                pos,
                cell(border_glyph(&lines, col, row, rect.area), content),
            );
        }
    }
}

/// Returns the line drawn at `col` and `row` of a pane of `area`, none inside the border.
fn border_glyph(lines: &Lines, col: u16, row: u16, area: Area) -> Option<char> {
    let (left, right) = (col == 0, col + 1 == area.cols);
    let (top, bottom) = (row == 0, row + 1 == area.rows);
    match (top, bottom, left, right) {
        (true, _, true, _) => Some(lines.top_left),
        (true, _, _, true) => Some(lines.top_right),
        (_, true, true, _) => Some(lines.bottom_left),
        (_, true, _, true) => Some(lines.bottom_right),
        (true, ..) | (_, true, ..) => Some(lines.horizontal),
        (_, _, true, _) | (_, _, _, true) => Some(lines.vertical),
        _ => None,
    }
}

fn cell(glyph: Option<char>, content: Content) -> Cell {
    let Some(glyph) = glyph else {
        return Cell {
            grapheme: Grapheme::blank(),
            ..Cell::default()
        };
    };
    Cell {
        grapheme: Grapheme::from_char(glyph),
        look: Look {
            content,
            ..Look::default()
        },
        ..Cell::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        frame::Frame,
        layout::{Fit, Size},
        theme::Theme,
    };

    /// Writes a letter on the first row of its rect.
    struct Letter;

    impl Element for Letter {
        fn is_dirty(&self) -> bool {
            true
        }

        fn layout(&self) -> Layout {
            Layout::FILL
        }

        fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
            let cell = Cell {
                grapheme: Grapheme::from_char('x'),
                ..Cell::default()
            };
            canvas.write(CellPosition::new(rect.col, rect.row), cell);
        }
    }

    fn text(frame: &Frame, row: u16) -> String {
        frame
            .row(row)
            .iter()
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect()
    }

    fn floating(cols: u16, rows: u16) -> Pane<Letter> {
        Pane::new(
            Layout::Float(Fit::centered(Size::Fixed(cols), Size::Fixed(rows))),
            Letter,
        )
    }

    #[test]
    fn a_pane_draws_its_border_around_what_it_holds() {
        let mut frame = Frame::new(Area::new(6, 4), None);
        let all = Rect::new(0, 0, Area::new(6, 4));

        Canvas::root(&mut frame, &Theme::PLAIN).child(&mut floating(4, 3), all);

        assert_eq!(
            [text(&frame, 0), text(&frame, 1), text(&frame, 2)],
            [" ╭──╮ ", " │x │ ", " ╰──╯ "],
            "the element is inside the border"
        );
        assert_eq!(text(&frame, 3), "      ", "nothing outside the pane");
    }

    #[test]
    fn a_pane_blanks_what_is_under_it() {
        let mut frame = Frame::new(Area::new(6, 3), None);
        let all = Rect::new(0, 0, Area::new(6, 3));
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        let mut under = Pane::new(Layout::FILL, Letter);

        canvas.child(&mut under, all);
        canvas.child(&mut floating(4, 3), all);

        assert_eq!(
            text(&frame, 1),
            "││x ││",
            "the float covers the x under it, and the pane below shows only at the edges"
        );
    }

    #[test]
    fn a_pane_takes_the_cursor_under_it_away() {
        let mut frame = Frame::new(Area::new(6, 4), None);
        let all = Rect::new(0, 0, Area::new(6, 4));
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        let mut cursor = Pane::new(Layout::FILL, Letter);

        canvas.child(&mut cursor, all);
        canvas.set_cursor(CellPosition::new(2, 1));
        canvas.child(&mut floating(4, 3), all);

        assert_eq!(frame.cursor(), None, "the pane covers the cursor's cell");
    }

    #[test]
    fn a_pane_with_no_room_draws_nothing() {
        let mut frame = Frame::new(Area::new(3, 3), None);
        let all = Rect::new(0, 0, Area::new(3, 3));

        Canvas::root(&mut frame, &Theme::PLAIN).child(&mut floating(0, 2), all);

        assert!(
            (0..3).all(|row| text(&frame, row) == "   "),
            "no cells, no border"
        );
    }
}
