use std::{num::NonZeroU16, time::Duration};

use az::SaturatingAs;

/// A wait that the user is told of once it takes long enough to notice: a file is read, an answer
/// is on its way. It covers what is waited for with a spinner, and what covers is for the consumer
/// to draw, over an element or over the whole screen, since the same wait is the same either way.
///
/// A wait that is over before `delay` shows nothing, so a file that is read at once doesn't
/// flash a cover. Past it the cover shows, and its frame goes on to the next every `each`.
///
/// There is no clock in here: it is told the time, as the `Animator` is, and says when it next
/// looks different.
///
/// After every public call a wait that has not begun shows nothing, and a frame shown is one of
/// the `frames`.
#[derive(Debug, Clone)]
pub struct Loading {
    delay: Duration,
    each: Duration,
    frames: NonZeroU16,
    /// When the wait began, none while nothing is waited for.
    since: Option<Duration>,
    /// The frame that showed at the last step, none while the cover isn't shown.
    shown: Option<u16>,
    is_dirty: bool,
}

impl Loading {
    /// A wait that shows after `delay`, and spins through `frames` frames, `each` for each.
    #[must_use]
    pub fn new(delay: Duration, each: Duration, frames: NonZeroU16) -> Self {
        Self {
            delay,
            each: each.max(Duration::from_nanos(1)),
            frames,
            since: None,
            shown: None,
            is_dirty: false,
        }
    }

    /// Changes how long it takes to show, for the wait now and the ones after it.
    pub fn set_delay(&mut self, delay: Duration) {
        self.delay = delay;
    }

    /// Begins to wait at `now`, and takes it there, so with no delay the cover is up at once. One
    /// that has begun goes on from when it did, so a wait that is asked for again, for another
    /// thing, doesn't start over and hide the cover or flash it.
    pub fn start(&mut self, now: Duration) {
        if self.since.is_none() {
            self.since = Some(now);
        }
        self.step(now);
        self.check_invariants();
    }

    /// Ends the wait, and the cover with it.
    pub fn stop(&mut self) {
        self.since = None;
        if self.shown.take().is_some() {
            self.is_dirty = true;
        }
        self.check_invariants();
    }

    #[must_use]
    pub fn is_waiting(&self) -> bool {
        self.since.is_some()
    }

    /// The frame to cover with as of the last step, none while nothing is to be shown.
    #[must_use]
    pub fn frame(&self) -> Option<u16> {
        self.shown
    }

    /// Takes it to `now`, and returns the first time after it that it looks different, none when
    /// it won't without a start or a stop.
    pub fn step(&mut self, now: Duration) -> Option<Duration> {
        let shown = self.frame_at(now);
        if shown != self.shown {
            self.shown = shown;
            self.is_dirty = true;
        }
        self.check_invariants();
        self.next_change(now)
    }

    /// Whether what it shows changed since the last `clear_dirty`.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.is_dirty
    }

    /// Forgets that it changed, for when it has been drawn.
    pub fn clear_dirty(&mut self) {
        self.is_dirty = false;
    }

    /// The first time after `now` that it looks different from what it is at `now`. A wait that
    /// has begun but not been stepped to its first time asks for it at `now`.
    #[must_use]
    pub fn next_wake(&self, now: Duration) -> Option<Duration> {
        let since = self.since?;
        if self.shown.is_none() && now >= since.saturating_add(self.delay) {
            return Some(now);
        }
        self.next_change(now)
    }

    fn frame_at(&self, now: Duration) -> Option<u16> {
        let begun = self.since?.saturating_add(self.delay);
        let spun = now.checked_sub(begun)?;
        let count = spun.as_nanos() / self.each.as_nanos();
        Some((count % u128::from(self.frames.get())).saturating_as())
    }

    fn next_change(&self, now: Duration) -> Option<Duration> {
        let begun = self.since?.saturating_add(self.delay);
        let Some(spun) = now.checked_sub(begun) else {
            return Some(begun);
        };
        let count = spun.as_nanos() / self.each.as_nanos();
        let next = self.each.as_nanos().saturating_mul(count + 1);
        Some(begun.saturating_add(Duration::from_nanos(next.saturating_as())))
    }

    /// Checks the rules every public function has to leave it in. Debug builds only.
    ///
    /// # Panics
    ///
    /// In debug builds, if a rule is broken.
    pub fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            self.since.is_some() || self.shown.is_none(),
            "a wait that has not begun, or has ended, shows nothing"
        );
        assert!(
            self.shown.is_none_or(|frame| frame < self.frames.get()),
            "a frame shown is one of the frames"
        );
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn loading() -> Loading {
        Loading::new(ms(150), ms(80), NonZeroU16::new(4).unwrap())
    }

    #[test]
    fn nothing_shows_until_the_delay_has_gone() {
        let mut loading = loading();
        loading.start(ms(1000));

        assert_eq!(loading.step(ms(1000)), Some(ms(1150)), "when it shows");
        assert_eq!(loading.frame(), None);
        loading.step(ms(1149));
        assert_eq!(loading.frame(), None);
        loading.step(ms(1150));
        assert_eq!(loading.frame(), Some(0));
        assert!(loading.is_dirty());
    }

    #[test]
    fn with_no_delay_a_start_shows_the_cover_at_once() {
        let mut loading = Loading::new(Duration::ZERO, ms(80), NonZeroU16::new(4).unwrap());

        loading.start(ms(500));

        assert_eq!(loading.frame(), Some(0), "with no step after it");
        assert!(loading.is_dirty());
    }

    #[test]
    fn a_wait_over_before_the_delay_never_shows() {
        let mut loading = loading();
        loading.start(ms(0));
        loading.step(ms(100));
        loading.clear_dirty();

        loading.stop();
        loading.step(ms(400));

        assert_eq!(loading.frame(), None);
        assert!(!loading.is_dirty(), "there was nothing to take away");
        assert_eq!(loading.next_wake(ms(400)), None);
    }

    #[test]
    fn the_frame_goes_on_every_so_often_and_wraps() {
        let mut loading = loading();
        loading.start(ms(0));

        assert_eq!(loading.step(ms(150)), Some(ms(230)));
        loading.step(ms(229));
        assert_eq!(loading.frame(), Some(0));
        loading.step(ms(230));
        assert_eq!(loading.frame(), Some(1));
        loading.step(ms(150 + 4 * 80));
        assert_eq!(loading.frame(), Some(0), "it wraps");
    }

    #[test]
    fn stopping_takes_the_cover_away_and_says_so() {
        let mut loading = loading();
        loading.start(ms(0));
        loading.step(ms(200));
        loading.clear_dirty();

        loading.stop();

        assert_eq!(loading.frame(), None);
        assert!(loading.is_dirty(), "it has to be drawn without");
        assert!(!loading.is_waiting());
    }

    #[test]
    fn starting_again_while_waiting_keeps_the_time_it_began() {
        let mut loading = loading();
        loading.start(ms(0));
        loading.start(ms(100));

        loading.step(ms(150));

        assert_eq!(loading.frame(), Some(0), "from the first start");
    }

    #[test]
    fn it_asks_for_the_time_to_show_it_at_once_when_that_has_come_without_a_step() {
        let mut loading = loading();
        loading.start(ms(0));

        assert_eq!(loading.next_wake(ms(50)), Some(ms(150)));
        assert_eq!(loading.next_wake(ms(500)), Some(ms(500)));
    }

    #[test]
    fn no_delay_shows_at_once() {
        let mut loading = Loading::new(Duration::ZERO, ms(80), NonZeroU16::MIN);
        loading.start(ms(7));

        loading.step(ms(7));

        assert_eq!(loading.frame(), Some(0));
        loading.check_invariants();
    }

    #[test]
    fn an_each_of_nothing_is_taken_as_a_nanosecond() {
        let mut loading = Loading::new(Duration::ZERO, Duration::ZERO, NonZeroU16::new(3).unwrap());
        loading.start(ms(0));

        loading.step(Duration::from_nanos(4));

        assert_eq!(loading.frame(), Some(1));
    }
}
