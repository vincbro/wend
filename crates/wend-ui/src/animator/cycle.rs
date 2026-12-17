use std::{num::NonZeroU16, time::Duration};

use az::SaturatingAs;

use crate::fixed::Fixed;

/// Frames that follow each other for as long each, and begin again after the last. Which frame it
/// is at a time is worked out from the time alone, counted from the start of the run.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cycle {
    frames: NonZeroU16,
    /// How long a frame shows, which is more than nothing.
    each: Duration,
}

impl Cycle {
    pub(super) fn new(frames: NonZeroU16, each: Duration) -> Self {
        Self {
            frames,
            each: each.max(Duration::from_nanos(1)),
        }
    }

    /// The number of the frame that shows at `now`.
    pub(super) fn value(self, now: Duration) -> Fixed {
        let passed = now.as_nanos() / self.each.as_nanos();
        let frame = passed % u128::from(self.frames.get());
        Fixed::from_units(frame.saturating_as())
    }

    /// When another frame than the one at `now` shows, none when there is only the one.
    pub(super) fn next_change(self, now: Duration) -> Option<Duration> {
        if self.frames.get() == 1 {
            return None;
        }
        let into = now.as_nanos() % self.each.as_nanos();
        let left = self.each.as_nanos() - into;
        Some(now.saturating_add(Duration::from_nanos(left.saturating_as())))
    }
}
