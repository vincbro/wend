//! Floats made with `wend-ui`. There is a text with a cursor that `h j k l` move, a box that
//! floats below the cursor, and a search that floats inside the bottom of that box. The box goes
//! above the cursor when there is more room there and shrinks when it fits on neither side, which
//! `+` and `-` make easy to see by changing how tall it wants to be. `x` scrolls the cursor out
//! of sight, which takes the box with it and the search with the box, and `f` closes the search.

use std::time::Duration;

use wend_term::{
    event::{Key, KeyCode},
    frame::Rect as Cells,
    style::Style,
};
use wend_ui::{Align, Fixed, Float, Id, Insets, Layout, Rect, Size, Source, Spec};

use crate::{
    paint::{Border, Painter, clipped},
    palette,
    scene::Scene,
    units::{to_cells, to_units},
};

const TEXT: Id = Id::new(1);
const CURSOR: Id = Id::new(2);
const HOVER: Id = Id::new(3);
const FIND: Id = Id::new(4);
const STATUS: Id = Id::new(5);

const HOVER_COLS: i32 = 46;

/// Where the cursor is in the text, from the corner of the inside of its border, none while it
/// is scrolled out of sight.
struct Cursor(Option<(i32, i32)>);

impl Source for Cursor {
    fn width(&mut self, _id: Id) -> Fixed {
        Fixed::ZERO
    }

    fn height(&mut self, _id: Id, _width: Fixed) -> Fixed {
        Fixed::ZERO
    }

    fn anchor(&mut self, _id: Id, text: Rect) -> Option<Rect> {
        let (col, row) = self.0?;
        Some(Rect::new(
            text.left + Fixed::from_units(col + 1),
            text.top + Fixed::from_units(row + 1),
            Fixed::ONE,
            Fixed::ONE,
        ))
    }
}

pub(crate) struct Floats {
    layout: Layout,
    cursor: (i32, i32),
    /// How many rows the box would have with all the room there is.
    wanted: i32,
    is_scrolled_away: bool,
    is_searching: bool,
}

impl Floats {
    pub(crate) fn new() -> Self {
        Self {
            layout: Layout::new(),
            cursor: (12, 6),
            wanted: 9,
            is_scrolled_away: false,
            is_searching: true,
        }
    }

    fn solve(&mut self, area: Cells) {
        let cols = i32::from(area.area.cols);
        let rows = i32::from(area.area.rows);
        // Inside the border of the text, which is over the line for the status
        self.cursor.0 = self.cursor.0.clamp(0, (cols - 3).max(0));
        self.cursor.1 = self.cursor.1.clamp(0, (rows - 4).max(0));
        let layout = &mut self.layout;
        layout.clear();
        layout.open(None, Spec::column().size(Size::GROW, Size::GROW));
        let text = layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
        layout.leaf(STATUS, Spec::row().size(Size::GROW, Size::units(1)));
        layout.close();
        let cursor = layout.anchor(CURSOR, text);
        let size = Spec::row().size(Size::units(HOVER_COLS), Size::units(self.wanted));
        let hover = layout.float_within(HOVER, cursor, text, Float::below(), size);
        if self.is_searching {
            let bottom = Float::inside(Align::Start, Align::End, Insets::all(Fixed::ONE));
            let size = Spec::row().size(Size::GROW, Size::units(1));
            layout.float(FIND, hover, bottom, size);
        }
        let mut source = Cursor((!self.is_scrolled_away).then_some(self.cursor));
        layout.solve(to_units(area), &mut source);
    }

    /// The cells of the box called `id`, none while it isn't placed.
    fn cells(&self, id: Id) -> Option<Cells> {
        self.layout.rect(id).map(to_cells)
    }

    fn status(&self) -> String {
        let wanted = self.wanted;
        match self.cells(HOVER) {
            Some(cells) => format!(
                " wants {wanted} rows, got {}   hjkl move   + - height   f search   x scroll away",
                cells.area.rows
            ),
            None => " the cursor is nowhere, so neither float is placed   x scroll back".into(),
        }
    }
}

impl Scene for Floats {
    fn name(&self) -> &'static str {
        "floats"
    }

    fn enter(&mut self, _now: Duration) {
        *self = Self::new();
    }

    fn key(&mut self, key: Key, _now: Duration) {
        match key.code {
            KeyCode::Char('h') => self.cursor.0 -= 2,
            KeyCode::Char('l') => self.cursor.0 += 2,
            KeyCode::Char('k') => self.cursor.1 -= 1,
            KeyCode::Char('j') => self.cursor.1 += 1,
            KeyCode::Char('+' | '=') => self.wanted = (self.wanted + 1).min(60),
            KeyCode::Char('-') => self.wanted = (self.wanted - 1).max(3),
            KeyCode::Char('f') => self.is_searching = !self.is_searching,
            KeyCode::Char('x') => self.is_scrolled_away = !self.is_scrolled_away,
            _ => {}
        }
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        self.solve(area);
        if let Some(text) = self.cells(TEXT) {
            painter.boxed(text, Border::Rounded, palette::BORDER, "text");
        }
        if let Some(cursor) = self.cells(CURSOR) {
            painter.fill(cursor, palette::CHOSEN);
        }
        if let Some(hover) = self.cells(HOVER) {
            painter.fill(hover, Style::NONE);
            painter.boxed(hover, Border::Rounded, palette::WARNING, "below the cursor");
        }
        if let Some(find) = self.cells(FIND) {
            painter.fill(find, palette::CHOSEN);
            let label = clipped("/ inside the box", find.area.cols);
            painter.text(find.col, find.row, &label, palette::CHOSEN);
        }
        if let Some(status) = self.cells(STATUS) {
            let line = clipped(&self.status(), status.area.cols);
            painter.text(status.col, status.row, &line, palette::DIM);
        }
    }
}

#[cfg(test)]
mod tests {
    use wend_term::frame::Area;

    use super::*;

    fn solved(change: impl FnOnce(&mut Floats)) -> Floats {
        let mut scene = Floats::new();
        change(&mut scene);
        scene.solve(Cells::new(0, 0, Area::new(80, 24)));
        scene
    }

    #[test]
    fn the_box_is_under_the_cursor() {
        let scene = solved(|_| {});

        assert_eq!(
            scene.cells(HOVER),
            Some(Cells::new(13, 8, Area::new(46, 9)))
        );
    }

    #[test]
    fn the_box_goes_over_a_cursor_near_the_bottom() {
        let scene = solved(|scene| scene.cursor.1 = 18);

        assert_eq!(
            scene.cells(HOVER),
            Some(Cells::new(13, 10, Area::new(46, 9)))
        );
    }

    #[test]
    fn a_cursor_that_is_scrolled_away_takes_the_box_and_the_search_with_it() {
        let scene = solved(|scene| scene.is_scrolled_away = true);

        assert_eq!((scene.cells(HOVER), scene.cells(FIND)), (None, None));
    }
}
