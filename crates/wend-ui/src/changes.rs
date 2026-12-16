//! Which boxes need drawing onto a frame that still holds the frame before.

use crate::{
    fixed::Fixed,
    id::Id,
    rect::{Rect, Snapped, snap},
};

/// A box of the frame before.
#[derive(Debug, Clone, Copy)]
struct Before {
    id: Id,
    cells: Snapped,
    /// Whether it has been marked in the frame that is being made.
    is_marked: bool,
}

/// A box of the frame that is being made.
#[derive(Debug, Clone, Copy)]
struct Marked {
    id: Id,
    cells: Snapped,
    is_dirty: bool,
    needs_drawing: bool,
}

/// Says which boxes to draw, for a frame that is drawn onto the one before it.
///
/// A frame goes: `begin`, `mark` every box from the bottom up, and `finish`. The consumer then
/// blanks the `uncovered` cells and draws each box that `needs_drawing`, from the bottom up.
///
/// A box is dirty when anything happened that changes how it is drawn. The consumer says so for
/// what only it can know, its data, and a box that is new, moved or resized is dirty without being
/// told. A box that closed is one that is no longer marked. From that, a box needs drawing when
///
/// - it is dirty,
/// - it shares a cell with what a box left behind by closing, moving or shrinking, since it may be
///   what shows there now, or
/// - it shares a cell with a box under it that is drawn, since that box is drawn over it.
///
/// This holds for boxes that fill their whole rect when they draw and nothing outside it, and that
/// keep their order. One that changes its place in the order is dirty. A box is compared as it is
/// on the grid, so a box that moves by less than a step has not moved.
///
/// What holds after every call: a box is marked once in a frame, and after `finish` the boxes that
/// are remembered for the next frame are the ones that were marked in this one.
#[derive(Debug, Clone)]
pub struct Changes {
    step: Fixed,
    before: Vec<Before>,
    marked: Vec<Marked>,
    uncovered: Vec<Snapped>,
}

impl Changes {
    /// Starts out knowing nothing, so every box of the first frame needs drawing. `step` is the
    /// units of a step of the grid.
    #[must_use]
    pub fn new(step: Fixed) -> Self {
        Self {
            step,
            before: Vec::new(),
            marked: Vec::new(),
            uncovered: Vec::new(),
        }
    }

    /// Forgets the frame before, for when it was lost, as it is by a resize, so every box of the
    /// next frame needs drawing. The consumer draws them on a blank frame.
    pub fn invalidate(&mut self) {
        self.before.clear();
        self.marked.clear();
        self.uncovered.clear();
        self.check_invariants();
    }

    /// Starts a frame.
    pub fn begin(&mut self) {
        self.marked.clear();
        self.uncovered.clear();
        for before in &mut self.before {
            before.is_marked = false;
        }
        self.check_invariants();
    }

    /// Notes that the box called `id` is at `rect`, over the boxes marked before it. `is_dirty` is
    /// whether it would draw something else than it did last.
    pub fn mark(&mut self, id: Id, rect: Rect, is_dirty: bool) {
        let cells = snap(rect, self.step);
        let before = self.before.iter_mut().find(|before| before.id == id);
        let moved_from = before.and_then(|before| {
            before.is_marked = true;
            (before.cells != cells).then_some(before.cells)
        });
        if let Some(old) = moved_from
            && !cells.contains(&old)
        {
            self.uncovered.push(old);
        }
        let is_new = !self.before.iter().any(|before| before.id == id);
        self.marked.push(Marked {
            id,
            cells,
            is_dirty: is_dirty || is_new || moved_from.is_some(),
            needs_drawing: false,
        });
        self.check_invariants();
    }

    /// Ends a frame, and works out what needs drawing.
    pub fn finish(&mut self) {
        let closed = self.before.iter().filter(|before| !before.is_marked);
        self.uncovered.extend(closed.map(|before| before.cells));
        for at in 0..self.marked.len() {
            let (under, rest) = self.marked.split_at_mut(at);
            let marked = &mut rest[0];
            let cells = marked.cells;
            marked.needs_drawing = marked.is_dirty
                || self.uncovered.iter().any(|left| left.intersects(&cells))
                || under
                    .iter()
                    .any(|below| below.needs_drawing && below.cells.intersects(&cells));
        }
        self.before.clear();
        self.before.extend(self.marked.iter().map(|marked| Before {
            id: marked.id,
            cells: marked.cells,
            is_marked: true,
        }));
        self.check_invariants();
    }

    /// Panics in a debug build when a box is in a frame twice.
    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (at, marked) in self.marked.iter().enumerate() {
            assert!(
                self.marked[..at].iter().all(|other| other.id != marked.id),
                "a box is marked once in a frame"
            );
        }
    }

    /// The cells that a box left behind, to blank before anything is drawn. They may overlap.
    #[must_use]
    pub fn uncovered(&self) -> &[Snapped] {
        &self.uncovered
    }

    /// Whether the box called `id` has to be drawn in this frame, after `finish`. One that was not
    /// marked doesn't.
    #[must_use]
    pub fn needs_drawing(&self, id: Id) -> bool {
        self.marked
            .iter()
            .any(|marked| marked.id == id && marked.needs_drawing)
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Id = Id::new(1);
    const TWO: Id = Id::new(2);
    const THREE: Id = Id::new(3);

    fn at(left: i32, width: i32) -> Rect {
        Rect::new(
            Fixed::from_units(left),
            Fixed::ZERO,
            Fixed::from_units(width),
            Fixed::ONE,
        )
    }

    /// Marks `boxes`, none of them dirty by its own account.
    fn frame(changes: &mut Changes, boxes: &[(Id, Rect)]) {
        dirty_frame(changes, boxes, &[]);
    }

    /// Marks `boxes`, with those in `dirty` saying that they are.
    fn dirty_frame(changes: &mut Changes, boxes: &[(Id, Rect)], dirty: &[Id]) {
        changes.begin();
        for &(id, rect) in boxes {
            changes.mark(id, rect, dirty.contains(&id));
        }
        changes.finish();
    }

    #[track_caller]
    fn check(before: &[(Id, Rect)], after: &[(Id, Rect)], dirty: &[Id], drawn: &[Id]) {
        let mut changes = Changes::new(Fixed::ONE);
        frame(&mut changes, before);
        dirty_frame(&mut changes, after, dirty);
        let found: Vec<Id> = [ONE, TWO, THREE]
            .into_iter()
            .filter(|&id| changes.needs_drawing(id))
            .collect();
        assert_eq!(found, drawn);
    }

    #[test]
    fn every_box_of_the_first_frame_is_drawn() {
        check(&[], &[(ONE, at(0, 5)), (TWO, at(5, 5))], &[], &[ONE, TWO]);
    }

    #[test]
    fn a_frame_like_the_one_before_draws_nothing() {
        let boxes = [(ONE, at(0, 5)), (TWO, at(5, 5))];
        check(&boxes, &boxes, &[], &[]);
    }

    #[test]
    fn a_dirty_box_is_drawn() {
        let boxes = [(ONE, at(0, 5)), (TWO, at(5, 5))];
        check(&boxes, &boxes, &[TWO], &[TWO]);
    }

    #[test]
    fn a_dirty_box_does_not_draw_what_is_under_it() {
        let boxes = [(ONE, at(0, 20)), (TWO, at(2, 3))];
        check(&boxes, &boxes, &[TWO], &[TWO]);
    }

    #[test]
    fn a_dirty_box_draws_what_is_over_it() {
        let boxes = [(ONE, at(0, 20)), (TWO, at(2, 3))];
        check(&boxes, &boxes, &[ONE], &[ONE, TWO]);
    }

    #[test]
    fn a_box_that_closed_draws_what_was_under_it() {
        let before = [(ONE, at(0, 20)), (TWO, at(2, 3))];
        check(&before, &[(ONE, at(0, 20))], &[], &[ONE]);
    }

    #[test]
    fn a_box_that_moved_draws_what_was_under_it() {
        let before = [(ONE, at(0, 5)), (TWO, at(2, 3))];
        check(
            &before,
            &[(ONE, at(0, 5)), (TWO, at(10, 3))],
            &[],
            &[ONE, TWO],
        );
    }

    #[test]
    fn a_box_that_shrank_draws_what_was_under_it() {
        let before = [(ONE, at(0, 20)), (TWO, at(2, 6))];
        check(
            &before,
            &[(ONE, at(0, 20)), (TWO, at(2, 3))],
            &[],
            &[ONE, TWO],
        );
    }

    #[test]
    fn a_box_that_grew_draws_nothing_under_it() {
        let before = [(ONE, at(0, 20)), (TWO, at(2, 3))];
        check(&before, &[(ONE, at(0, 20)), (TWO, at(2, 6))], &[], &[TWO]);
    }

    #[test]
    fn a_box_over_one_that_is_drawn_again_for_what_closed_is_drawn_too() {
        let before = [(ONE, at(0, 20)), (TWO, at(2, 3)), (THREE, at(15, 3))];
        check(&before, &before[..2], &[], &[ONE, TWO]);
    }

    #[test]
    fn what_a_closed_box_left_behind_is_uncovered() {
        let mut changes = Changes::new(Fixed::ONE);
        frame(&mut changes, &[(ONE, at(5, 3))]);

        frame(&mut changes, &[]);

        assert_eq!(changes.uncovered(), [snap(at(5, 3), Fixed::ONE)]);
    }

    #[test]
    fn a_box_that_moves_less_than_a_step_has_not_moved() {
        let nudged = Rect::new(
            Fixed::from_raw(40),
            Fixed::ZERO,
            Fixed::from_units(5),
            Fixed::ONE,
        );
        check(&[(ONE, at(0, 5))], &[(ONE, nudged)], &[], &[]);
    }

    #[test]
    fn every_box_is_drawn_again_once_the_frame_before_is_forgotten() {
        let mut changes = Changes::new(Fixed::ONE);
        let boxes = [(ONE, at(0, 5))];
        frame(&mut changes, &boxes);

        changes.invalidate();
        frame(&mut changes, &boxes);

        assert!(changes.needs_drawing(ONE));
    }
}
