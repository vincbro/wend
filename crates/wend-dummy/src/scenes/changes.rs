//! Drawing only what changed. The frame the scene draws into holds what it drew last, and each
//! box is dirty or not: a tile when the keys `a`, `s`, `d` and `f` change its count, the panel when
//! its animation moves. `wend-ui`'s `Changes` says from that which boxes to draw. The line under
//! the tiles counts what the last draw did. `o` slides a panel in, which moves every tile, so
//! every tile is drawn while it moves, and a draw with nothing changed draws nothing.

use std::time::Duration;

use wend_term::{
    event::{Key, KeyCode},
    frame::Rect as Cells,
    style::Style,
};
use wend_ui::{Animator, Changes as Marks, Easing, Extent, Fixed, Id, Layout, Rect, Size, Spec};

use crate::{
    paint::{Border, Painter},
    palette,
    scene::Scene,
    units::{CELL, snapped_to_cells, to_cells, to_units},
};

const ROOT: Id = Id::new(0);
const PANEL: Id = Id::new(5);
const PANEL_WIDTH: Id = Id::new(10);
/// The tiles have the ids 1 to 4.
const TILES: [(char, Id); 4] = [
    ('a', Id::new(1)),
    ('s', Id::new(2)),
    ('d', Id::new(3)),
    ('f', Id::new(4)),
];
const SLIDE: Duration = Duration::from_millis(400);
const OPEN: i32 = 24;

pub(crate) struct Changes {
    animator: Animator,
    layout: Layout,
    marks: Marks,
    /// How many times each tile has been bumped.
    counts: [u64; 4],
    /// The tiles whose count has changed since they were drawn.
    dirty: [bool; 4],
    is_open: bool,
    /// How many boxes the last draw drew.
    drawn: usize,
}

impl Changes {
    pub(crate) fn new() -> Self {
        let mut animator = Animator::new();
        animator.own(PANEL_WIDTH, PANEL);
        Self {
            animator,
            layout: Layout::new(),
            marks: Marks::new(CELL),
            counts: [0; 4],
            dirty: [false; 4],
            is_open: false,
            drawn: 0,
        }
    }

    fn solve(&mut self, area: Cells) {
        let panel = self.animator.value(PANEL_WIDTH);
        let layout = &mut self.layout;
        layout.clear();
        layout.open(Some(ROOT), Spec::row().size(Size::GROW, Size::GROW));
        layout.open(None, Spec::row().size(Size::GROW, Size::GROW));
        for (_, id) in TILES {
            layout.leaf(id, Spec::row().size(Size::GROW, Size::GROW));
        }
        layout.close();
        layout.leaf(PANEL, Spec::row().size(Size::Fixed(panel), Size::GROW));
        layout.close();
        layout.solve(to_units(area), &mut |_: Id, _: Fixed| Extent::default());
    }

    fn rect(&self, id: Id) -> Rect {
        self.layout.rect(id).unwrap_or_default()
    }

    /// Draws the boxes that need it onto what the last draw left.
    fn redraw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        self.solve(area);
        self.marks.begin();
        for (at, (_, id)) in TILES.into_iter().enumerate() {
            self.marks.mark(id, self.rect(id), self.dirty[at]);
        }
        self.marks
            .mark(PANEL, self.rect(PANEL), self.animator.is_dirty(PANEL));
        self.marks.finish();
        self.dirty = [false; 4];
        self.animator.clear_dirty();

        for left in self.marks.uncovered() {
            painter.fill(snapped_to_cells(*left), Style::NONE);
        }
        self.drawn = 0;
        for (at, (_, id)) in TILES.into_iter().enumerate() {
            if self.marks.needs_drawing(id) {
                draw_tile(painter, to_cells(self.rect(id)), at, self.counts[at]);
                self.drawn += 1;
            }
        }
        if self.marks.needs_drawing(PANEL) {
            draw_panel(painter, to_cells(self.rect(PANEL)));
            self.drawn += 1;
        }
    }
}

fn draw_tile(painter: &mut Painter<'_>, cells: Cells, at: usize, count: u64) {
    painter.fill(cells, Style::NONE);
    painter.boxed(
        cells,
        Border::Rounded,
        palette::BORDER,
        &format!("tile {}", at + 1),
    );
    let count = format!("changed {count} times");
    let inside = cells.inset(1);
    let text: String = count.chars().take(usize::from(inside.area.cols)).collect();
    painter.text(inside.col, inside.row, &text, palette::PLAIN);
}

fn draw_panel(painter: &mut Painter<'_>, cells: Cells) {
    painter.fill(cells, Style::NONE);
    painter.boxed(cells, Border::Rounded, palette::WARNING, "panel");
}

impl Scene for Changes {
    fn name(&self) -> &'static str {
        "changes"
    }

    fn enter(&mut self, _now: Duration) {
        *self = Self::new();
    }

    fn key(&mut self, key: Key, now: Duration) {
        let KeyCode::Char(character) = key.code else {
            return;
        };
        if character == 'o' {
            self.is_open = !self.is_open;
            let width = if self.is_open { OPEN } else { 0 };
            self.animator.animate(
                now,
                PANEL_WIDTH,
                Fixed::from_units(width),
                SLIDE,
                Easing::EaseInOut,
            );
        } else if let Some(at) = TILES.iter().position(|&(bump, _)| bump == character) {
            self.counts[at] += 1;
            self.dirty[at] = true;
        }
    }

    fn step(&mut self, now: Duration, _area: Cells) -> Option<Duration> {
        self.animator.step(now, CELL)
    }

    fn kept(&self, area: Cells) -> Option<Cells> {
        Some(area.split_bottom(1).1)
    }

    fn invalidate(&mut self) {
        self.marks.invalidate();
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        let (line, tiles) = area.split_bottom(1);
        self.redraw(painter, tiles);
        let facts = format!(
            " a s d f change a tile · o slides the panel · last draw: {} boxes",
            self.drawn
        );
        painter.text(line.col, line.row, &facts, palette::STATUS);
    }
}

#[cfg(test)]
mod tests {
    use wend_term::frame::{Area, Frame};

    use super::*;

    fn area() -> Cells {
        Cells::new(0, 0, Area::new(80, 20))
    }

    fn bump(scene: &mut Changes, character: char, now: Duration) {
        scene.key(Key::new(KeyCode::Char(character)), now);
    }

    /// Draws onto a frame, and gives how many boxes it drew.
    fn draw(scene: &mut Changes) -> usize {
        let mut frame = Frame::new(area().area, None);
        scene.draw(&mut Painter::new(&mut frame), area());
        scene.drawn
    }

    fn cells(frame: &Frame) -> Vec<String> {
        frame.iter().map(|(_, cell)| format!("{cell:?}")).collect()
    }

    #[test]
    fn the_first_draw_is_of_everything_and_the_next_of_nothing() {
        let mut scene = Changes::new();

        assert_eq!(draw(&mut scene), 5);
        assert_eq!(draw(&mut scene), 0);
    }

    #[test]
    fn a_tile_that_is_bumped_is_the_only_box_drawn_again() {
        let mut scene = Changes::new();
        draw(&mut scene);

        bump(&mut scene, 's', Duration::ZERO);

        assert_eq!(draw(&mut scene), 1);
        assert_eq!(draw(&mut scene), 0);
    }

    #[test]
    fn a_panel_that_slides_moves_every_tile() {
        let mut scene = Changes::new();
        draw(&mut scene);

        bump(&mut scene, 'o', Duration::ZERO);
        scene.step(SLIDE / 2, area());

        assert_eq!(draw(&mut scene), 5);
    }

    #[track_caller]
    fn draws_what_a_full_draw_would(scene: &mut Changes, kept: &mut Frame) {
        let tiles = area().split_bottom(1).1;
        scene.redraw(&mut Painter::new(kept), tiles);
        let mut whole = Frame::new(tiles.area, None);
        scene.invalidate();
        scene.redraw(&mut Painter::new(&mut whole), tiles);
        assert_eq!(cells(kept), cells(&whole));
    }

    #[test]
    fn what_is_drawn_onto_the_frame_before_is_what_a_full_draw_would_be() {
        let mut scene = Changes::new();
        let mut kept = Frame::new(area().split_bottom(1).1.area, None);
        let mut now = Duration::ZERO;
        for key in ['a', 'o', 's', 'o', 'f', 'a'] {
            bump(&mut scene, key, now);
            draws_what_a_full_draw_would(&mut scene, &mut kept);
            while let Some(next) = scene.step(now, area()) {
                now = next;
                draws_what_a_full_draw_would(&mut scene, &mut kept);
            }
            draws_what_a_full_draw_would(&mut scene, &mut kept);
        }
    }
}
