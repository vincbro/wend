//! A layout made with `wend-ui`: the shape of the editor, a gutter and the text side by side over
//! a status bar, and a panel at the side that slides open and shut. Each box is put on the
//! cells by `wend-ui`'s `snap` and drawn to fill the rect it was given. Resize the window to see
//! it follow, and press `o` to open or close the panel.

use std::time::Duration;

use wend_term::{
    event::{Key, KeyCode},
    frame::Rect as Cells,
    units,
};
use wend_ui::{Animator, Easing, Fixed, Id, Layout, Rect, Size, Spec};

use crate::{
    paint::{Border, Painter, clipped},
    palette,
    scene::Scene,
};

const ROOT: Id = Id::new(0);
const GUTTER: Id = Id::new(1);
const TEXT: Id = Id::new(2);
const PANEL: Id = Id::new(3);
const STATUS: Id = Id::new(4);

/// The panel's width, which is the value that moves.
const PANEL_WIDTH: Id = Id::new(10);
const SLIDE: Duration = Duration::from_millis(500);
/// The widest the panel opens, and the least of the width of the window it opens in.
const OPEN: i32 = 32;
const SMALLEST_WINDOW: i32 = 60;

pub(crate) struct LayoutScene {
    animator: Animator,
    layout: Layout,
    is_open: bool,
}

impl LayoutScene {
    pub(crate) fn new() -> Self {
        Self {
            animator: Animator::new(),
            layout: Layout::new(),
            is_open: true,
        }
    }

    /// Sets the panel moving to open or shut, from the width it has at `now`.
    fn slide(&mut self, now: Duration) {
        let width = if self.is_open { OPEN } else { 0 };
        let easing = if self.is_open {
            Easing::EaseOut
        } else {
            Easing::EaseIn
        };
        self.animator
            .animate(now, PANEL_WIDTH, Fixed::from_units(width), SLIDE, easing);
    }

    /// Builds the boxes and puts them in `area`.
    fn solve(&mut self, area: Cells) {
        let panel = self.animator.value(PANEL_WIDTH);
        let layout = &mut self.layout;
        layout.clear();
        layout.open(Some(ROOT), Spec::column().size(Size::GROW, Size::GROW));
        layout.open(None, Spec::row().size(Size::GROW, Size::GROW));
        layout.leaf(GUTTER, Spec::row().size(Size::units(5), Size::GROW));
        layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
        layout.leaf(PANEL, Spec::row().size(Size::Fixed(panel), Size::GROW));
        layout.close();
        layout.leaf(STATUS, Spec::row().size(Size::GROW, Size::units(1)));
        layout.close();
        // Nothing here is measured, every size is a number or what is left
        layout.solve(units::to_units(area), &mut ());
    }

    fn rect(&self, id: Id) -> Rect {
        self.layout.rect(id).unwrap_or_default()
    }
}

impl Scene for LayoutScene {
    fn name(&self) -> &'static str {
        "layout"
    }

    fn enter(&mut self, now: Duration) {
        self.is_open = true;
        self.animator.set(PANEL_WIDTH, Fixed::ZERO);
        self.slide(now);
    }

    fn key(&mut self, key: Key, now: Duration) {
        if key.code == KeyCode::Char('o') {
            self.is_open = !self.is_open;
            self.slide(now);
        }
    }

    fn step(&mut self, now: Duration, _area: Cells) -> Option<Duration> {
        self.animator.step(now, units::CELL)
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        // A panel is only worth its room in a window that has it to spare
        let narrow = i32::from(area.area.cols) < SMALLEST_WINDOW;
        if narrow && self.is_open {
            self.animator.set(PANEL_WIDTH, Fixed::ZERO);
        }
        self.solve(area);

        let gutter = units::to_cells(self.rect(GUTTER));
        let text = units::to_cells(self.rect(TEXT));
        let panel = units::to_cells(self.rect(PANEL));
        let status = units::to_cells(self.rect(STATUS));

        painter.boxed(gutter, Border::Square, palette::DIM, "");
        for row in 1..gutter.area.rows.saturating_sub(1) {
            let number = format!("{row:>2}");
            painter.text(
                gutter.col + 1,
                gutter.row + row,
                &number,
                palette::LINE_NUMBER,
            );
        }
        painter.boxed(text, Border::Rounded, palette::BORDER, "text");
        painter.lines(
            text.inset(1),
            &[
                "this is a box that grows: it has all that the gutter, the panel",
                "and the status bar leave, and it follows the size of the window.",
                "",
                "its edges are fractions of a cell while the panel moves, and",
                "snap puts each on the nearest cell, so the text never tears.",
            ],
        );
        if panel.area.cols > 0 {
            painter.boxed(panel, Border::Rounded, palette::WARNING, "panel");
            painter.lines(panel.inset(1), &["diagnostics", "open files", "outline"]);
        }
        painter.fill(status, palette::STATUS);
        let width = self.animator.value(PANEL_WIDTH);
        let facts = format!(
            " o opens and shuts the panel · panel {width} units is {} cells wide · {} boxes",
            panel.area.cols,
            self.layout.len()
        );
        painter.text(
            status.col,
            status.row,
            &clipped(&facts, status.area.cols),
            palette::STATUS,
        );
    }
}

#[cfg(test)]
mod tests {
    use wend_term::frame::Area;

    use super::*;

    fn area() -> Cells {
        Cells::new(0, 0, Area::new(100, 30))
    }

    #[test]
    fn the_text_gets_what_the_gutter_and_the_panel_leave() {
        let mut scene = LayoutScene::new();
        scene.enter(Duration::ZERO);
        scene.step(SLIDE * 2, area());

        scene.solve(area());

        let widths = [GUTTER, TEXT, PANEL].map(|id| units::to_cells(scene.rect(id)).area.cols);
        assert_eq!(widths, [5, 100 - 5 - 32, 32]);
        assert_eq!(units::to_cells(scene.rect(STATUS)).area.rows, 1);
    }

    #[test]
    fn the_panel_slides_and_the_boxes_beside_it_follow() {
        let mut scene = LayoutScene::new();
        scene.enter(Duration::ZERO);

        scene.step(SLIDE / 2, area());
        scene.solve(area());

        let panel = units::to_cells(scene.rect(PANEL)).area.cols;
        let text = units::to_cells(scene.rect(TEXT)).area.cols;
        assert!((1..32).contains(&panel), "half way is {panel}");
        assert_eq!(
            u16::from(5_u8) + text + panel,
            100,
            "the row is always whole"
        );
    }

    #[test]
    fn it_asks_to_be_drawn_while_the_panel_moves_and_not_after() {
        let mut scene = LayoutScene::new();
        scene.enter(Duration::ZERO);
        let mut now = Duration::ZERO;
        let mut draws = 0;

        while let Some(next) = scene.step(now, area()) {
            now = next;
            draws += 1;
            assert!(draws < 200);
        }

        assert!(draws > 10, "{draws}");
        assert!(now <= SLIDE + Duration::from_millis(40));
    }

    #[test]
    fn a_key_turns_the_panel_round_from_where_it_is() {
        let mut scene = LayoutScene::new();
        scene.enter(Duration::ZERO);
        scene.step(SLIDE / 2, area());
        let before = scene.animator.value(PANEL_WIDTH);

        scene.key(Key::new(KeyCode::Char('o')), SLIDE / 2);

        assert_eq!(scene.animator.value(PANEL_WIDTH), before, "no jump");
        scene.step(SLIDE * 4, area());
        assert_eq!(
            scene.animator.value(PANEL_WIDTH),
            Fixed::ZERO,
            "and it is shut"
        );
    }
}
