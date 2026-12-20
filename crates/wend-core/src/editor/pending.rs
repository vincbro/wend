use std::time::Duration;

use wend_ui::Loading;

use crate::layout::text;

/// How many answers of one kind the frontend still owes, and the wait that shows while there are
/// any: a file that is read, a text that is written.
///
/// The frontend answers every ask exactly once, with what was asked for or with a failure, so
/// the count goes up with each ask and down with each answer. An answer that wasn't asked for
/// leaves it at nothing and no lower.
///
/// After every public call the wait is going on exactly when something is owed.
#[derive(Debug)]
pub(super) struct Pending {
    owed: u32,
    loading: Loading,
    /// The time since the editor started, as last told.
    now: Duration,
}

impl Pending {
    /// Waits for nothing, and covers what it waits for once `delay` has passed.
    pub(super) fn new(delay: Duration) -> Self {
        Self {
            owed: 0,
            loading: text::loading(delay),
            now: Duration::ZERO,
        }
    }

    pub(super) fn set_delay(&mut self, delay: Duration) {
        self.loading.set_delay(delay);
    }

    /// Says one more thing was asked for.
    pub(super) fn asked(&mut self) {
        self.owed += 1;
        self.loading.start(self.now);
        self.check_invariants();
    }

    /// Says one thing that was asked for was answered.
    pub(super) fn answered(&mut self) {
        self.owed = self.owed.saturating_sub(1);
        if self.owed == 0 {
            self.loading.stop();
        }
        self.check_invariants();
    }

    /// Says it is `now` since the editor started.
    pub(super) fn tick(&mut self, now: Duration) {
        self.now = now.max(self.now);
        self.loading.step(self.now);
    }

    /// When the wait next looks different, none while nothing is owed.
    pub(super) fn next_wake(&self) -> Option<Duration> {
        self.loading.next_wake(self.now)
    }

    /// The frame of the spinner to cover with, none while the wait doesn't show.
    pub(super) fn frame(&self) -> Option<u16> {
        self.loading.frame()
    }

    /// Whether the cover changed since it was drawn.
    pub(super) fn is_dirty(&self) -> bool {
        self.loading.is_dirty()
    }

    /// Says what shows of the wait is drawn.
    pub(super) fn mark_drawn(&mut self) {
        self.loading.clear_dirty();
    }

    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.loading.check_invariants();
        assert_eq!(
            self.loading.is_waiting(),
            self.owed > 0,
            "it waits exactly while something is owed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn it_covers_from_the_ask_with_no_delay_and_until_the_last_answer() {
        let mut pending = Pending::new(Duration::ZERO);
        assert_eq!(pending.frame(), None, "nothing is owed");

        pending.asked();
        pending.asked();
        assert!(pending.frame().is_some());

        pending.answered();
        assert!(pending.frame().is_some(), "one is still owed");
        pending.answered();
        assert_eq!(pending.frame(), None);
        assert_eq!(pending.next_wake(), None);
    }

    #[test]
    fn an_answer_nobody_asked_for_owes_nothing() {
        let mut pending = Pending::new(Duration::ZERO);

        pending.answered();
        pending.asked();

        assert!(pending.frame().is_some(), "it is not a debt of one lower");
    }

    #[test]
    fn with_a_delay_it_covers_only_once_the_delay_has_passed() {
        let mut pending = Pending::new(ms(150));
        pending.asked();
        assert_eq!(pending.frame(), None);
        assert_eq!(pending.next_wake(), Some(ms(150)));

        pending.tick(ms(149));
        assert_eq!(pending.frame(), None);
        pending.tick(ms(150));
        assert!(pending.frame().is_some());

        pending.answered();
        assert_eq!(pending.frame(), None);
    }
}
