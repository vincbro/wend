use std::time::Duration;

use az::SaturatingAs;
use wend_ui::{Animator, Easing, Fixed, Id};

use super::{Notice, SHOWN, size};
use crate::config::{Animation, Motion};

/// The boxes there are to draw with. One that slides out is still on the screen, so there have to
/// be more of them than have a place.
const SLOTS: usize = SHOWN * 2;

/// What every animated value of the boxes belongs to. They are drawn together.
const OWNER: Id = Id::new(u32::MAX);

/// How far right of its place the box in slot `index` is, in columns.
fn slide(index: usize) -> Id {
    Id::new(index.saturating_as::<u32>() * 2)
}

/// The row the box in slot `index` is drawn at, from the top of the stack.
fn top(index: usize) -> Id {
    Id::new(index.saturating_as::<u32>() * 2 + 1)
}

/// A box on the screen, which shows one notice after the other. It holds the notice it shows,
/// since the history may drop that one while the box is still sliding out.
#[derive(Debug)]
enum Slot {
    Free,
    /// Has a place in the stack: `row` is the row it is in or on its way to.
    Shown {
        notice: Notice,
        row: i32,
    },
    /// Sliding out, and off the screen at `until`.
    Leaving {
        notice: Notice,
        row: i32,
        until: Duration,
    },
}

impl Slot {
    fn notice(&self) -> Option<&Notice> {
        match self {
            Self::Free => None,
            Self::Shown { notice, .. } | Self::Leaving { notice, .. } => Some(notice),
        }
    }

    fn holds(&self, serial: u64) -> bool {
        self.notice().is_some_and(|notice| notice.serial == serial)
    }
}

/// A box to draw, and where it is at the time of the last step.
#[derive(Debug)]
pub(super) struct Placed<'a> {
    pub(super) notice: &'a Notice,
    /// How many columns right of its place it is.
    pub(super) slide: u16,
    /// How many rows under the top of the stack it is.
    pub(super) top: u16,
}

/// The boxes the notices are shown in, and how they move. The values they move by belong to the
/// slot and not the notice, so there are never more of them than there are slots.
///
/// It decides nothing about which notices are shown: `settle` is given those, and makes the boxes
/// come, go and move for them.
///
/// After every public call no more boxes have a place than `SHOWN`, and no notice is in two boxes.
#[derive(Debug)]
pub(super) struct Slots {
    animator: Animator,
    boxes: [Slot; SLOTS],
    motion: Motion,
    animation: Animation,
    /// The columns there are to draw in, which decide how a notice wraps and so how tall it is.
    cols: u16,
}

impl Slots {
    pub(super) fn new(motion: Motion, animation: Animation) -> Self {
        let mut animator = Animator::new();
        for index in 0..SLOTS {
            animator.own(slide(index), OWNER);
            animator.own(top(index), OWNER);
        }
        Self {
            animator,
            boxes: [const { Slot::Free }; SLOTS],
            motion,
            animation,
            cols: 0,
        }
    }

    pub(super) fn set_motion(&mut self, motion: Motion, animation: Animation) {
        self.motion = motion;
        self.animation = animation;
    }

    fn slide_in(&self) -> Duration {
        self.animation.message_in.duration()
    }

    fn slide_out(&self) -> Duration {
        self.animation.message_out.duration()
    }

    fn shift(&self) -> Duration {
        self.animation.message_move.duration()
    }

    /// Takes the motions to `now`.
    pub(super) fn step(&mut self, now: Duration) {
        self.animator.step(now, Fixed::ONE);
    }

    /// When there is next something to do: a box shows something else by moving, or
    /// `next_event` comes.
    pub(super) fn next_wake(&self) -> Option<Duration> {
        let wakes = [self.animator.next_wake(), self.next_event()];
        wakes.into_iter().flatten().min()
    }

    /// Whether a box has moved since `clear_dirty`.
    pub(super) fn is_dirty(&self) -> bool {
        self.animator.is_dirty(OWNER)
    }

    pub(super) fn clear_dirty(&mut self) {
        self.animator.clear_dirty();
    }

    /// When a box next has to come, go or be freed: the first of the times the shown ones expire
    /// and the leaving ones are off the screen.
    pub(super) fn next_event(&self) -> Option<Duration> {
        self.boxes
            .iter()
            .filter_map(|slot| match slot {
                Slot::Free => None,
                Slot::Shown { notice, .. } => Some(notice.expires),
                Slot::Leaving { until, .. } => Some(*until),
            })
            .min()
    }

    /// Starts whatever has to start at `at` for `wanted` to be what has a place, the newest first
    /// and at most `SHOWN` of them: first the exits, then the moves of those that stay, and last
    /// the entrances.
    pub(super) fn settle(&mut self, at: Duration, wanted: &[Option<Notice>; SHOWN]) {
        let mut has_exits = false;
        for index in 0..SLOTS {
            has_exits |= self.end_or_begin_exit(index, wanted, at);
        }
        let move_after = if has_exits {
            self.turn(self.slide_out())
        } else {
            Duration::ZERO
        };

        let mut has_moves = false;
        let mut row = 0;
        let mut arriving = [const { None }; SHOWN];
        for (notice, arrival) in wanted.iter().flatten().zip(&mut arriving) {
            let held = self.boxes.iter().position(|slot| slot.holds(notice.serial));
            match held {
                Some(index) => has_moves |= self.keep(index, row, at, move_after),
                None => *arrival = Some((notice, row)),
            }
            row += i32::from(size(&notice.text, self.cols).rows);
        }

        let enter_after = if has_moves {
            move_after + self.turn(self.shift())
        } else {
            move_after
        };
        for (notice, row) in arriving.into_iter().flatten() {
            self.enter(notice.clone(), row, at, enter_after);
        }
        self.check_invariants();
    }

    /// Fits the boxes to `cols` columns. The notices wrap differently in them, so whatever was
    /// moving is put where it was going, and what was sliding out is gone. In as many columns as
    /// before nothing wraps differently, so nothing is done. Returns whether anything was.
    pub(super) fn fit(&mut self, cols: u16) -> bool {
        if cols == self.cols {
            return false;
        }
        self.cols = cols;
        for slot in &mut self.boxes {
            if matches!(slot, Slot::Leaving { .. }) {
                *slot = Slot::Free;
            }
        }
        // By serial from the newest, which is the order of the stack
        let mut above = None;
        let mut row = 0;
        while let Some((index, serial)) = self.newest_under(above) {
            self.animator.set(slide(index), Fixed::ZERO);
            self.animator.set(top(index), Fixed::from_units(row));
            if let Slot::Shown { notice, row: held } = &mut self.boxes[index] {
                *held = row;
                row += i32::from(size(&notice.text, cols).rows);
            }
            above = Some(serial);
        }
        self.check_invariants();
        true
    }

    /// The boxes to draw, those on their way out first so they are under what takes their place.
    pub(super) fn placed(&self) -> impl Iterator<Item = Placed<'_>> {
        let leaving = |slot: &Slot| matches!(slot, Slot::Leaving { .. });
        let shown = |slot: &Slot| matches!(slot, Slot::Shown { .. });
        let indexed = || self.boxes.iter().enumerate();
        indexed()
            .filter(move |(_, slot)| leaving(slot))
            .chain(indexed().filter(move |(_, slot)| shown(slot)))
            .filter_map(|(index, slot)| {
                Some(Placed {
                    notice: slot.notice()?,
                    slide: self.animator.value(slide(index)).round().saturating_as(),
                    top: self.animator.value(top(index)).round().saturating_as(),
                })
            })
    }

    /// The box with a place that shows the newest notice older than `above`, or the newest of all.
    fn newest_under(&self, above: Option<u64>) -> Option<(usize, u64)> {
        let shown = self
            .boxes
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| match slot {
                Slot::Shown { notice, .. } => Some((index, notice.serial)),
                Slot::Free | Slot::Leaving { .. } => None,
            });
        shown
            .filter(|&(_, held)| above.is_none_or(|above| held < above))
            .max_by_key(|&(_, held)| held)
    }

    /// How long something waits for a motion of `length` that goes before it.
    fn turn(&self, length: Duration) -> Duration {
        match self.motion {
            Motion::Together => Duration::ZERO,
            Motion::InTurn => length,
        }
    }

    /// The slide that has all of a box for `notice` past the right edge.
    fn off(&self, notice: &Notice) -> Fixed {
        Fixed::from_units(i32::from(size(&notice.text, self.cols).cols))
    }

    /// Frees slot `index` if its box is off the screen, and starts it sliding out if what it shows
    /// is no longer among `wanted`. Returns whether it started.
    fn end_or_begin_exit(
        &mut self,
        index: usize,
        wanted: &[Option<Notice>; SHOWN],
        at: Duration,
    ) -> bool {
        match &self.boxes[index] {
            Slot::Leaving { until, .. } if *until <= at => self.boxes[index] = Slot::Free,
            Slot::Shown { notice, row } if !is_among(wanted, notice.serial) => {
                // Nothing slides when it takes no time, so there is nothing to wait for
                if self.slide_out().is_zero() {
                    self.boxes[index] = Slot::Free;
                    return false;
                }
                let (notice, row) = (notice.clone(), *row);
                let off = self.off(&notice);
                self.animator
                    .animate(at, slide(index), off, self.slide_out(), Easing::EaseIn);
                self.boxes[index] = Slot::Leaving {
                    notice,
                    row,
                    until: at.saturating_add(self.slide_out()),
                };
                return true;
            }
            Slot::Free | Slot::Shown { .. } | Slot::Leaving { .. } => {}
        }
        false
    }

    /// Sends the box in slot `index`, which already shows a wanted notice, to `row`, and back in
    /// if it was on its way out. Returns whether it has to move to another row.
    fn keep(&mut self, index: usize, row: i32, at: Duration, after: Duration) -> bool {
        let (notice, before) = match &self.boxes[index] {
            Slot::Free => return false,
            Slot::Shown { notice, row } => (notice.clone(), *row),
            Slot::Leaving { notice, row, .. } => {
                let length = self.slide_in();
                self.animator
                    .animate(at, slide(index), Fixed::ZERO, length, Easing::EaseOut);
                (notice.clone(), *row)
            }
        };
        self.boxes[index] = Slot::Shown { notice, row };
        if before == row {
            return false;
        }
        let to = Fixed::from_units(row);
        let length = self.shift();
        self.animator
            .animate_after(at, after, top(index), to, length, Easing::EaseInOut);
        true
    }

    /// Gives `notice` a box to slide in with at `row`, after `after`: a free one, or else the one
    /// that is furthest through sliding out.
    fn enter(&mut self, notice: Notice, row: i32, at: Duration, after: Duration) {
        let spare = self
            .boxes
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| match slot {
                Slot::Free => Some((index, Duration::ZERO)),
                Slot::Leaving { until, .. } => Some((index, *until)),
                Slot::Shown { .. } => None,
            })
            .min_by_key(|&(_, until)| until);
        let (index, _) = spare.expect("there are more slots than boxes that have a place");
        self.animator.set(top(index), Fixed::from_units(row));
        self.animator.set(slide(index), self.off(&notice));
        let length = self.slide_in();
        self.animator.animate_after(
            at,
            after,
            slide(index),
            Fixed::ZERO,
            length,
            Easing::EaseOut,
        );
        self.boxes[index] = Slot::Shown { notice, row };
    }

    /// Checks the rules every public function has to leave it in. Debug builds only.
    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        let shown = self
            .boxes
            .iter()
            .filter(|slot| matches!(slot, Slot::Shown { .. }))
            .count();
        assert!(
            shown <= SHOWN,
            "settle gives a place to what is wanted only"
        );
        for (index, slot) in self.boxes.iter().enumerate() {
            let Some(notice) = slot.notice() else {
                continue;
            };
            assert!(
                self.boxes[..index]
                    .iter()
                    .all(|other| !other.holds(notice.serial)),
                "a notice that comes back keeps the box it has"
            );
        }
    }
}

fn is_among(wanted: &[Option<Notice>; SHOWN], serial: u64) -> bool {
    wanted
        .iter()
        .flatten()
        .any(|notice| notice.serial == serial)
}
