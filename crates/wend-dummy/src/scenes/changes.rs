//! Drawing only what changed. The scene keeps the frame it drew, and each box has a revision that
//! the keys `a`, `s`, `d` and `f` bump for its tile. `wend-ui`'s `Changes` says which boxes
//! differ from the last frame, and only those are drawn again onto the frame that is kept, which
//! is then copied to the screen. The line under the tiles counts what the last draw did. `o`
//! slides a panel in, which moves every tile, so every tile is drawn while it moves, and a draw
//! with nothing changed draws nothing.

use std::time::Duration;

use wend_term::{
    event::{Key, KeyCode},
    frame::{Area, Frame, Rect as Cells},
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
    /// The frame as it was drawn, which is only drawn on where something changed.
    kept: Frame,
    /// How many times each tile has been bumped.
    revisions: [u64; 4],
    is_open: bool,
    /// What the last draw did, as the boxes drawn and the cells that were damaged.
    drawn: usize,
    damaged: usize,
}

impl Changes {
    pub(crate) fn new() -> Self {
        Self {
            animator: Animator::new(),
            layout: Layout::new(),
            marks: Marks::new(CELL),
            kept: Frame::new(Area::new(0, 0), None),
            revisions: [0; 4],
            is_open: false,
            drawn: 0,
            damaged: 0,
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

    /// Draws what changed onto the kept frame, and gives how many boxes it drew.
    fn redraw(&mut self, area: Cells) {
        self.solve(area);
        if self.kept.area() != area.area {
            self.kept.resize(area.area);
            self.marks.invalidate();
        }
        self.marks.begin();
        for (at, (_, id)) in (0..).zip(TILES) {
            self.marks.mark(id, self.rect(id), self.revisions[at]);
        }
        self.marks.mark(PANEL, self.rect(PANEL), 0);
        self.marks.finish();

        let mut painter = Painter::new(&mut self.kept);
        // What was on a damaged cell is gone, whatever is drawn over it
        self.damaged = 0;
        for damage in self.marks.damage() {
            let cells = snapped_to_cells(*damage);
            self.damaged += usize::from(cells.area.cols) * usize::from(cells.area.rows);
            painter.fill(cells, Style::NONE);
        }
        self.drawn = 0;
        for (at, (_, id)) in (0..).zip(TILES) {
            let rect = self.layout.rect(id).unwrap_or_default();
            if self.marks.needs_drawing(rect) {
                draw_tile(&mut painter, to_cells(rect), at, self.revisions[at]);
                self.drawn += 1;
            }
        }
        let rect = self.layout.rect(PANEL).unwrap_or_default();
        if self.marks.needs_drawing(rect) {
            draw_panel(&mut painter, to_cells(rect));
            self.drawn += 1;
        }
    }
}

fn draw_tile(painter: &mut Painter<'_>, cells: Cells, at: usize, revision: u64) {
    painter.boxed(
        cells,
        Border::Rounded,
        palette::BORDER,
        &format!("tile {}", at + 1),
    );
    let count = format!("drawn {revision} times");
    let inside = cells.inset(1);
    let text: String = count.chars().take(usize::from(inside.area.cols)).collect();
    painter.text(inside.col, inside.row, &text, palette::PLAIN);
}

fn draw_panel(painter: &mut Painter<'_>, cells: Cells) {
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
            self.revisions[at] += 1;
        }
    }

    fn step(&mut self, now: Duration, _area: Cells) -> Option<Duration> {
        self.animator.step(now, CELL)
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        let (line, tiles) = area.split_bottom(1);
        self.redraw(tiles);
        painter.blit(&self.kept, tiles);
        let facts = format!(
            " a s d f redraw a tile · o slides the panel · last draw: {} of 4 tiles and the panel, {} cells",
            self.drawn, self.damaged
        );
        painter.text(line.col, line.row, &facts, palette::STATUS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Cells {
        Cells::new(0, 0, Area::new(80, 20))
    }

    fn bump(scene: &mut Changes, character: char, now: Duration) {
        scene.key(Key::new(KeyCode::Char(character)), now);
    }

    /// Draws, onto a frame the size of the area, and gives how many boxes it drew.
    fn draw(scene: &mut Changes) -> usize {
        let mut shown = Frame::new(area().area, None);
        scene.draw(&mut Painter::new(&mut shown), area());
        scene.drawn
    }

    fn cells(frame: &Frame) -> Vec<String> {
        frame.iter().map(|(_, cell)| format!("{cell:?}")).collect()
    }

    #[test]
    fn the_first_draw_is_of_everything_and_the_next_of_nothing() {
        let mut scene = Changes::new();

        // The panel is shut, which is no box to draw
        assert_eq!(draw(&mut scene), 4);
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

    #[test]
    fn what_is_drawn_again_is_what_a_full_draw_would_be() {
        let mut scene = Changes::new();
        let mut now = Duration::ZERO;
        draw(&mut scene);
        for key in ['a', 'o', 's', 'o', 'f', 'a'] {
            bump(&mut scene, key, now);
            while let Some(next) = scene.step(now, area()) {
                now = next;
                draw(&mut scene);
            }
            draw(&mut scene);
        }
        let incremental = cells(&scene.kept);

        scene.marks.invalidate();
        scene.kept.clear();
        scene.redraw(area().split_bottom(1).1);

        assert_eq!(incremental, cells(&scene.kept));
    }
}
