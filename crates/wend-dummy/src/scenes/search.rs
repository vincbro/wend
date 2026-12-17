//! The shape of the editor's search, made with `wend-ui`: a box that is a percent of the window
//! wide and as tall as what is in it, with results that shrink when the window has no room for
//! all of them. `j` and `k` add and take away results and `c` clears them or brings back a full
//! box, and the box grows and shrinks to what there is, `s` slowly. The box itself isn't what
//! moves: the rows the results get are animated, and the layout does the rest. Make the window
//! short to see the results give up their rows while the query keeps its own.

use std::time::Duration;

use wend_term::{
    event::{Key, KeyCode},
    frame::Rect as Cells,
    style::Style,
};
use wend_ui::{Align, Animator, Easing, Fixed, Id, Insets, Layout, Size, Source, Spec};

use crate::{
    paint::{Border, Painter, clipped},
    palette,
    scene::Scene,
    units::{CELL, to_cells, to_units},
};

const WINDOW: Id = Id::new(1);
const QUERY: Id = Id::new(2);
const DIVIDER: Id = Id::new(3);
const RESULTS: Id = Id::new(4);
const STATUS: Id = Id::new(5);

/// The rows under the query, which are the line and the results, and the value that moves.
const BODY: Id = Id::new(10);
const RESIZE: Duration = Duration::from_millis(140);
/// How many times longer a motion takes when it is shown slowly.
const SLOWER: u32 = 8;

/// The most results the box shows at once.
const MOST_SHOWN: i32 = 10;
/// The rows of the box when it is at its tallest: the results, the query, the line between them
/// and the border.
const TALLEST: i32 = MOST_SHOWN + 4;

/// How tall the results are right now.
struct Results(Fixed);

impl Source for Results {
    fn width(&mut self, _id: Id) -> Fixed {
        Fixed::ZERO
    }

    fn height(&mut self, _id: Id, _width: Fixed) -> Fixed {
        self.0
    }
}

pub(crate) struct Search {
    layout: Layout,
    animator: Animator,
    found: i32,
    /// How many results there are rows for, which is more than were found while the box is still
    /// closing over the ones that went.
    drawn: i32,
    /// The rows the scene had at the last step, none before the first.
    rows: Option<u16>,
    is_slow: bool,
}

impl Search {
    pub(crate) fn new() -> Self {
        Self {
            layout: Layout::new(),
            animator: Animator::new(),
            found: 6,
            drawn: 6,
            rows: None,
            is_slow: false,
        }
    }

    /// How many rows there are to be under the query once nothing moves, in a scene of `rows`.
    fn body(&self, rows: u16) -> Fixed {
        let wanted = match self.found {
            0 => 0,
            found => 1 + found.min(MOST_SHOWN),
        };
        // The status line, the border and the query. Rows there is no room for aren't animated to,
        // or the box would sit still for part of the motion
        let room = (i32::from(rows) - 4).max(0);
        Fixed::from_units(wanted.min(room))
    }

    fn set_found(&mut self, found: i32, now: Duration) {
        self.found = found;
        self.drawn = self.drawn.max(found);
        let Some(rows) = self.rows else {
            return;
        };
        let length = if self.is_slow {
            RESIZE * SLOWER
        } else {
            RESIZE
        };
        self.animator
            .animate(now, BODY, self.body(rows), length, Easing::EaseOut);
    }

    fn solve(&mut self, area: Cells) {
        let rows = i32::from(area.area.rows.saturating_sub(1));
        let body = self.animator.value(BODY);
        let layout = &mut self.layout;
        layout.clear();
        layout.open(None, Spec::column().size(Size::GROW, Size::GROW));
        let middle = Spec::column().size(Size::GROW, Size::GROW);
        layout.open(None, middle.main(Align::Center).cross(Align::Center));
        // The room the box has at its tallest is what is centered, so its top stays put
        let room = Size::units(TALLEST.min(rows));
        layout.open(None, Spec::column().size(Size::Percent(60), room));
        let up_to_room = Size::Shrink {
            min: Fixed::ZERO,
            max: Fixed::MAX,
        };
        let window = Spec::column()
            .size(Size::GROW, up_to_room)
            .padding(Insets::all(Fixed::ONE));
        layout.open(Some(WINDOW), window);
        layout.leaf(QUERY, Spec::row().size(Size::GROW, Size::units(1)));
        if body > Fixed::ZERO {
            let line = Size::Fixed(body.min(Fixed::ONE));
            layout.leaf(DIVIDER, Spec::row().size(Size::GROW, line));
            let most = Size::Shrink {
                min: Fixed::ZERO,
                max: Fixed::from_units(MOST_SHOWN),
            };
            layout.leaf(RESULTS, Spec::row().size(Size::GROW, most));
        }
        layout.close();
        layout.close();
        layout.close();
        layout.leaf(STATUS, Spec::row().size(Size::GROW, Size::units(1)));
        layout.close();
        let results = (body - Fixed::ONE).max(Fixed::ZERO);
        layout.solve(to_units(area), &mut Results(results));
    }

    /// The cells of the box called `id`, none while there is no such box.
    fn cells(&self, id: Id) -> Option<Cells> {
        self.layout.rect(id).map(to_cells)
    }
}

impl Scene for Search {
    fn name(&self) -> &'static str {
        "search"
    }

    fn enter(&mut self, _now: Duration) {
        *self = Self::new();
    }

    fn key(&mut self, key: Key, now: Duration) {
        match key.code {
            KeyCode::Char('j') => self.set_found((self.found + 1).min(99), now),
            KeyCode::Char('k') => self.set_found((self.found - 1).max(0), now),
            KeyCode::Char('c') => {
                let found = if self.found == 0 { MOST_SHOWN } else { 0 };
                self.set_found(found, now);
            }
            KeyCode::Char('s') => self.is_slow = !self.is_slow,
            _ => {}
        }
    }

    fn step(&mut self, now: Duration, area: Cells) -> Option<Duration> {
        // It opens at its size, and a window that changed size has it at its new one at once
        if self.rows != Some(area.area.rows) {
            self.rows = Some(area.area.rows);
            self.animator.set(BODY, self.body(area.area.rows));
        }
        let wake = self.animator.step(now, CELL);
        if !self.animator.is_moving() {
            self.drawn = self.found;
        }
        wake
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        self.solve(area);
        if let Some(window) = self.cells(WINDOW) {
            painter.fill(window, Style::NONE);
            painter.boxed(window, Border::Rounded, palette::BORDER, "search");
        }
        if let Some(query) = self.cells(QUERY) {
            painter.text(
                query.col,
                query.row,
                &clipped("> wend", query.area.cols),
                Style::NONE,
            );
        }
        if let Some(divider) = self.cells(DIVIDER).filter(|at| at.area.rows > 0) {
            let line = "─".repeat(divider.area.width());
            painter.text(divider.col, divider.row, &line, palette::DIM);
        }
        let shown = self.cells(RESULTS).map_or(0, |results| results.area.rows);
        if let Some(results) = self.cells(RESULTS) {
            let drawn = u16::try_from(self.drawn).unwrap_or(0);
            for row in 0..results.area.rows.min(drawn) {
                let line = clipped(&format!("src/result_{row}.rs"), results.area.cols);
                painter.text(results.col, results.row + row, &line, Style::NONE);
            }
        }
        if let Some(status) = self.cells(STATUS) {
            let line = format!(
                " {} found, {shown} rows   j k more or fewer   c clear or fill   s {}",
                self.found,
                if self.is_slow { "normal speed" } else { "slow" }
            );
            let line = clipped(&line, status.area.cols);
            painter.text(status.col, status.row, &line, palette::DIM);
        }
    }
}

#[cfg(test)]
mod tests {
    use wend_term::frame::Area;

    use super::*;

    fn area(cols: u16, rows: u16) -> Cells {
        Cells::new(0, 0, Area::new(cols, rows))
    }

    fn solved(cols: u16, rows: u16, found: i32) -> Search {
        let mut scene = Search::new();
        scene.found = found;
        scene.step(Duration::ZERO, area(cols, rows));
        scene.solve(area(cols, rows));
        scene
    }

    /// How tall the box is at `now`, in a window of 80 by 31.
    fn height_at(scene: &mut Search, now: Duration) -> u16 {
        scene.step(now, area(80, 31));
        scene.solve(area(80, 31));
        scene.cells(WINDOW).unwrap().area.rows
    }

    #[test]
    fn the_box_grows_to_new_results_over_time() {
        let mut scene = solved(80, 31, 0);

        scene.set_found(10, Duration::ZERO);

        assert_eq!(height_at(&mut scene, Duration::ZERO), 3, "not at once");
        let half_way = height_at(&mut scene, RESIZE / 3);
        assert!((4..14).contains(&half_way), "{half_way}");
        assert_eq!(height_at(&mut scene, RESIZE), 14);
    }

    #[test]
    fn the_box_closes_over_the_results_that_went() {
        let mut scene = solved(80, 31, 10);

        scene.set_found(0, Duration::ZERO);

        height_at(&mut scene, RESIZE / 5);
        assert_eq!(scene.drawn, 10, "they are drawn while it closes");
        assert_eq!(height_at(&mut scene, RESIZE), 3);
        assert_eq!(scene.drawn, 0);
    }

    #[test]
    fn a_window_that_changes_size_has_the_box_at_its_size_at_once() {
        let mut scene = solved(80, 31, 10);

        let wake = scene.step(Duration::ZERO, area(80, 10));
        scene.solve(area(80, 10));

        assert_eq!(wake, None);
        assert_eq!(scene.cells(WINDOW).unwrap().area.rows, 9);
    }

    #[test]
    fn the_box_is_as_tall_as_the_query_and_the_results() {
        let scene = solved(80, 31, 6);

        assert_eq!(
            scene.cells(WINDOW),
            Some(Cells::new(16, 8, Area::new(48, 10)))
        );
        assert_eq!(
            scene.cells(RESULTS),
            Some(Cells::new(17, 11, Area::new(46, 6)))
        );
    }

    #[test]
    fn the_top_stays_where_it_is_as_the_results_come_and_go() {
        let tops = [0, 3, 10, 40].map(|found| solved(80, 31, found).cells(WINDOW).map(|at| at.row));

        assert_eq!(tops, [Some(8); 4]);
    }

    #[test]
    fn a_short_window_takes_rows_from_the_results_and_not_the_query() {
        let scene = solved(80, 10, 10);

        assert_eq!(scene.cells(QUERY).map(|at| at.area.rows), Some(1));
        assert_eq!(scene.cells(RESULTS).map(|at| at.area.rows), Some(5));
        assert_eq!(scene.cells(WINDOW).map(|at| at.area.rows), Some(9));
    }
}
