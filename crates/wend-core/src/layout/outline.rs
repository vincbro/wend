use crate::{
    config::Border,
    frame::{Area, Cell, CellPosition, Content, Grapheme, Look, Rect},
    layout::Canvas,
};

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
    use crate::{frame::Frame, theme::Theme};

    fn text(frame: &Frame, row: u16) -> String {
        frame
            .row(row)
            .iter()
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect()
    }

    #[test]
    fn an_outline_is_drawn_on_the_edge_and_blanks_what_is_inside() {
        let mut frame = Frame::new(Area::new(6, 4), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        let letter = Cell {
            grapheme: Grapheme::from_char('x'),
            ..Cell::default()
        };
        canvas.write(CellPosition::new(2, 1), letter);

        draw_outline(
            Rect::new(1, 0, Area::new(4, 3)),
            Content::Border,
            &mut canvas,
        );

        assert_eq!(
            [text(&frame, 0), text(&frame, 1), text(&frame, 2)],
            [" ╭──╮ ", " │  │ ", " ╰──╯ "],
            "the x under it is gone"
        );
        assert_eq!(text(&frame, 3), "      ", "nothing outside");
    }

    #[test]
    fn an_outline_takes_the_cursor_under_it_away() {
        let mut frame = Frame::new(Area::new(6, 4), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        canvas.set_cursor(CellPosition::new(2, 1));

        draw_outline(
            Rect::new(1, 0, Area::new(4, 3)),
            Content::Border,
            &mut canvas.lifted(Rect::new(0, 0, Area::new(6, 4))),
        );

        assert_eq!(frame.cursor(), None, "it covers the cursor's cell");
    }

    #[test]
    fn an_outline_with_no_room_draws_nothing() {
        let mut frame = Frame::new(Area::new(3, 3), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);

        draw_outline(
            Rect::new(0, 0, Area::new(0, 2)),
            Content::Border,
            &mut canvas,
        );

        assert!((0..3).all(|row| text(&frame, row) == "   "));
    }
}
