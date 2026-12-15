//! Which boxes need drawing again: the ones that are new, that moved, that show something else or
//! that went, and what they cover.

use crate::{
    fixed::Fixed,
    id::Id,
    rect::{Rect, Snapped, snap},
};

/// What was known of a box the last time it was marked.
#[derive(Debug, Clone, Copy)]
struct Entry {
    id: Id,
    cells: Snapped,
    revision: u64,
    seen: bool,
}

/// Remembers the boxes of the frame before, and says which of this one differ.
///
/// A frame goes: `begin`, `mark` every box with where it is and a revision of what it shows, and
/// `finish`. The cells that differ are then the `damage`, and a box needs drawing if it is
/// `damaged`, which is when it shares a cell with it, since what is drawn under it or over it
/// changed too. A box is compared as it is on the grid, so a box that moves by less than a step
/// is no change.
///
/// What holds after every call: a box is remembered once, and after `finish` every box that is
/// remembered was marked in that frame.
///
/// A revision is the consumer's: a number that is another number whenever what the box shows is
/// another, so a counter it bumps with each edit does.
#[derive(Debug, Clone)]
pub struct Changes {
    step: Fixed,
    entries: Vec<Entry>,
    damage: Vec<Snapped>,
}

impl Changes {
    /// Starts out knowing nothing, so the first frame is damaged all over. `step` is the units of
    /// a step of the grid.
    #[must_use]
    pub fn new(step: Fixed) -> Self {
        Self {
            step,
            entries: Vec::new(),
            damage: Vec::new(),
        }
    }

    /// Forgets what is on screen, for when it was lost, as it is by a resize, so the next frame
    /// is damaged all over.
    pub fn invalidate(&mut self) {
        self.entries.clear();
        self.check_invariants();
    }

    /// Starts a frame.
    pub fn begin(&mut self) {
        self.damage.clear();
        for entry in &mut self.entries {
            entry.seen = false;
        }
        self.check_invariants();
    }

    /// Notes that a box called `id` is at `rect` and shows what `revision` says.
    pub fn mark(&mut self, id: Id, rect: Rect, revision: u64) {
        let cells = snap(rect, self.step);
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            self.damage.push(cells);
            self.entries.push(Entry {
                id,
                cells,
                revision,
                seen: true,
            });
            self.check_invariants();
            return;
        };
        entry.seen = true;
        if entry.cells != cells {
            self.damage.push(entry.cells);
            self.damage.push(cells);
        } else if entry.revision != revision {
            self.damage.push(cells);
        }
        entry.cells = cells;
        entry.revision = revision;
        self.check_invariants();
    }

    /// Ends a frame: a box that was not marked is gone, and its cells are damaged.
    pub fn finish(&mut self) {
        let damage = &mut self.damage;
        self.entries.retain(|entry| {
            if !entry.seen {
                damage.push(entry.cells);
            }
            entry.seen
        });
        debug_assert!(
            self.entries.iter().all(|entry| entry.seen),
            "a box that is remembered after a frame was marked in it"
        );
        self.check_invariants();
    }

    /// Panics in a debug build when a box is remembered twice.
    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (at, entry) in self.entries.iter().enumerate() {
            assert!(
                self.entries[..at].iter().all(|other| other.id != entry.id),
                "a box is remembered once"
            );
        }
    }

    /// The cells that differ from the frame before, as several that may overlap.
    #[must_use]
    pub fn damage(&self) -> &[Snapped] {
        &self.damage
    }

    /// Whether `rect` shares a cell with the damage, so it has to be drawn again.
    #[must_use]
    pub fn needs_drawing(&self, rect: Rect) -> bool {
        let cells = snap(rect, self.step);
        self.damage.iter().any(|damaged| damaged.intersects(&cells))
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Id = Id::new(1);
    const TWO: Id = Id::new(2);

    fn at(left: i32, width: i32) -> Rect {
        Rect::new(
            Fixed::from_units(left),
            Fixed::ZERO,
            Fixed::from_units(width),
            Fixed::ONE,
        )
    }

    /// A frame of boxes that are `(id, rect, revision)`.
    fn frame(changes: &mut Changes, boxes: &[(Id, Rect, u64)]) {
        changes.begin();
        for &(id, rect, revision) in boxes {
            changes.mark(id, rect, revision);
        }
        changes.finish();
    }

    #[test]
    fn the_first_frame_is_damaged_all_over() {
        let mut changes = Changes::new(Fixed::ONE);

        frame(&mut changes, &[(ONE, at(0, 5), 0), (TWO, at(5, 5), 0)]);

        assert!(changes.needs_drawing(at(0, 5)) && changes.needs_drawing(at(5, 5)));
    }

    #[test]
    fn a_frame_like_the_one_before_is_no_damage() {
        let mut changes = Changes::new(Fixed::ONE);
        let boxes = [(ONE, at(0, 5), 0), (TWO, at(5, 5), 0)];
        frame(&mut changes, &boxes);

        frame(&mut changes, &boxes);

        assert!(!changes.needs_drawing(at(0, 10)));
    }

    #[test]
    fn a_box_that_shows_something_else_is_the_only_one_damaged() {
        let mut changes = Changes::new(Fixed::ONE);
        frame(&mut changes, &[(ONE, at(0, 5), 0), (TWO, at(5, 5), 0)]);

        frame(&mut changes, &[(ONE, at(0, 5), 0), (TWO, at(5, 5), 1)]);

        assert!(!changes.needs_drawing(at(0, 5)));
        assert!(changes.needs_drawing(at(5, 5)));
    }

    #[test]
    fn a_box_that_moved_damages_where_it_was_and_where_it_is() {
        let mut changes = Changes::new(Fixed::ONE);
        frame(&mut changes, &[(ONE, at(0, 5), 0)]);

        frame(&mut changes, &[(ONE, at(10, 5), 0)]);

        assert!(changes.needs_drawing(at(0, 5)), "where it was");
        assert!(changes.needs_drawing(at(10, 5)), "where it is");
        assert!(!changes.needs_drawing(at(6, 3)), "and not between");
    }

    #[test]
    fn a_box_that_moves_less_than_a_step_is_no_change() {
        let mut changes = Changes::new(Fixed::ONE);
        frame(&mut changes, &[(ONE, at(0, 5), 0)]);
        let nudged = Rect::new(
            Fixed::from_raw(40),
            Fixed::ZERO,
            Fixed::from_units(5),
            Fixed::ONE,
        );

        frame(&mut changes, &[(ONE, nudged, 0)]);

        assert!(!changes.needs_drawing(at(0, 5)));
    }

    #[test]
    fn a_box_that_went_damages_where_it_was() {
        let mut changes = Changes::new(Fixed::ONE);
        frame(&mut changes, &[(ONE, at(0, 5), 0), (TWO, at(5, 5), 0)]);

        frame(&mut changes, &[(ONE, at(0, 5), 0)]);

        assert!(changes.needs_drawing(at(5, 5)));
        assert!(!changes.needs_drawing(at(0, 5)));
    }

    #[test]
    fn what_is_forgotten_is_damaged_all_over_again() {
        let mut changes = Changes::new(Fixed::ONE);
        let boxes = [(ONE, at(0, 5), 0)];
        frame(&mut changes, &boxes);

        changes.invalidate();
        frame(&mut changes, &boxes);

        assert!(changes.needs_drawing(at(0, 5)));
    }
}
