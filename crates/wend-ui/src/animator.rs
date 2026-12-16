use std::time::Duration;

use crate::{easing::Easing, fixed::Fixed, id::Id, tween::Tween};

/// The least time a wake is asked for after the step it follows, so many values that change at
/// different times aren't asked for more often than a screen can show. It is a sixtieth of a
/// second. What shows comes from the time of the step, so the changes that fall inside the gap
/// are shown by the next step and nothing is lost.
pub const MIN_GAP: Duration = Duration::from_micros(16_667);

#[derive(Debug, Clone, Copy)]
struct Slot {
    id: Id,
    /// The element that is drawn differently when the value changes, if one was named.
    owner: Option<Id>,
    /// Whether the value has shown as something else since the dirt was last cleared.
    is_dirty: bool,
    /// What it is at the time of the last step.
    value: Fixed,
    /// The motion it is in the middle of, if any.
    motion: Option<Tween>,
}

/// Holds values that move, and says when to look at them again.
///
/// Time comes in as the time since the run began, which each [`Animator::step`] is given. What a
/// value is at that time is worked out from where its motion began, so stepping later than
/// asked jumps to that time, stepping sooner shows that time, and stepping twice at the same time
/// is the same as once.
///
/// What holds after every call: a value is held once, and no motion began after the time of the
/// last step.
#[derive(Debug, Clone)]
pub struct Animator {
    slots: Vec<Slot>,
    /// The time of the last step, which a motion that is started now begins at.
    now: Duration,
    /// The least time between a step and the wake that is asked for after it.
    min_gap: Duration,
}

impl Default for Animator {
    fn default() -> Self {
        Self::new()
    }
}

impl Animator {
    #[must_use]
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            now: Duration::ZERO,
            min_gap: MIN_GAP,
        }
    }

    /// An animator that asks for a wake no sooner than `min_gap` after a step.
    #[must_use]
    pub fn with_min_gap(min_gap: Duration) -> Self {
        Self {
            min_gap,
            ..Self::new()
        }
    }

    /// Panics in a debug build when a value is held twice or a motion begins in the future.
    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (at, slot) in self.slots.iter().enumerate() {
            assert!(
                self.slots[..at].iter().all(|other| other.id != slot.id),
                "a value is held once"
            );
            assert!(
                slot.motion.is_none_or(|motion| motion.start() <= self.now),
                "no motion begins after the time of the last step"
            );
        }
    }

    /// The time of the last step.
    #[must_use]
    pub fn now(&self) -> Duration {
        self.now
    }

    /// Sets `id` to `value` at once, and ends any motion it was in.
    pub fn set(&mut self, id: Id, value: Fixed) {
        match self.slots.iter_mut().find(|slot| slot.id == id) {
            Some(slot) => {
                slot.is_dirty |= slot.value != value;
                slot.value = value;
                slot.motion = None;
            }
            None => self.slots.push(Slot {
                id,
                owner: None,
                is_dirty: true,
                value,
                motion: None,
            }),
        }
        self.check_invariants();
    }

    /// Moves `id` to `to` over `length`, starting at `now` from the value it has then, so one
    /// that was already moving carries on from where it is and doesn't jump. A value that isn't
    /// held yet has nowhere to come from, so it is `to` at once.
    ///
    /// A `now` before the last step's is taken as that time, since time doesn't go back. What is
    /// shown is still what the last step said, until the next step.
    pub fn animate(&mut self, now: Duration, id: Id, to: Fixed, length: Duration, easing: Easing) {
        self.now = self.now.max(now);
        let now = self.now;
        let Some(slot) = self.slots.iter_mut().find(|slot| slot.id == id) else {
            self.set(id, to);
            return;
        };
        let from = slot.motion.map_or(slot.value, |motion| motion.value(now));
        slot.motion = Some(Tween::new(from, to, now, length, easing));
        self.check_invariants();
    }

    /// What `id` is at the time of the last step, nothing for one that isn't held.
    #[must_use]
    pub fn value(&self, id: Id) -> Fixed {
        self.slots
            .iter()
            .find(|slot| slot.id == id)
            .map_or(Fixed::ZERO, |slot| slot.value)
    }

    /// Says that the value `id` is part of how the element `owner` is drawn, so the element is
    /// dirty when the value changes. A value that isn't held yet is held at nothing.
    pub fn own(&mut self, id: Id, owner: Id) {
        if !self.slots.iter().any(|slot| slot.id == id) {
            self.set(id, Fixed::ZERO);
        }
        for slot in self.slots.iter_mut().filter(|slot| slot.id == id) {
            slot.owner = Some(owner);
        }
        self.check_invariants();
    }

    /// Whether a value of `owner` has shown as something else since the last `clear_dirty`. A step
    /// that leaves a value on the same step of the grid doesn't count.
    #[must_use]
    pub fn is_dirty(&self, owner: Id) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.owner == Some(owner) && slot.is_dirty)
    }

    /// Forgets what was dirty, for when it has been drawn.
    pub fn clear_dirty(&mut self) {
        for slot in &mut self.slots {
            slot.is_dirty = false;
        }
        self.check_invariants();
    }

    /// Whether anything is in the middle of a motion.
    #[must_use]
    pub fn is_moving(&self) -> bool {
        self.slots.iter().any(|slot| slot.motion.is_some())
    }

    /// Takes the time to `now`, and returns when the next step is wanted: the first time that
    /// something moving, counted in steps of `step` units, shows as another number of them, or
    /// the end of a motion that shows no more. None when nothing is moving.
    ///
    /// A `now` before the last step's is taken as that time, since time doesn't go back.
    pub fn step(&mut self, now: Duration, step: Fixed) -> Option<Duration> {
        self.now = self.now.max(now);
        let now = self.now;
        let mut next: Option<Duration> = None;
        for slot in &mut self.slots {
            let Some(motion) = slot.motion else {
                continue;
            };
            let value = motion.value(now);
            slot.is_dirty |= value.in_steps(step) != slot.value.in_steps(step);
            slot.value = value;
            if motion.is_finished(now) {
                slot.motion = None;
            } else {
                // A motion that shows nothing new is still stepped at its end, so the value it
                // ends at is held and it is over, which a layer waiting for it can see
                let change = motion
                    .next_change(now, step)
                    .unwrap_or_else(|| motion.end());
                next = Some(next.map_or(change, |soonest| soonest.min(change)));
            }
        }
        self.check_invariants();
        next.map(|change| change.max(now.saturating_add(self.min_gap)))
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    const SLOT: Id = Id::new(1);

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// An animator with `SLOT` at nothing, on its way to 30 units in a second from time 0.
    fn sliding() -> Animator {
        let mut animator = Animator::new();
        animator.set(SLOT, Fixed::ZERO);
        animator.animate(
            animator.now(),
            SLOT,
            Fixed::from_units(30),
            ms(1000),
            Easing::Linear,
        );
        animator
    }

    const OWNER: Id = Id::new(9);

    /// Whether the owner of `SLOT` is dirty after a step to `now`, from a clean start.
    fn is_dirty_at(now: Duration) -> bool {
        let mut animator = sliding();
        animator.own(SLOT, OWNER);
        animator.clear_dirty();
        animator.step(now, Fixed::ONE);
        animator.is_dirty(OWNER)
    }

    #[test]
    fn a_value_that_reaches_another_step_of_the_grid_makes_its_owner_dirty() {
        assert!(is_dirty_at(ms(500)));
    }

    #[test]
    fn a_value_that_moves_less_than_a_step_leaves_its_owner_clean() {
        assert!(!is_dirty_at(ms(5)));
    }

    #[test]
    fn a_step_shows_the_value_at_its_time() {
        let mut animator = sliding();

        animator.step(ms(500), Fixed::ONE);

        assert_eq!(animator.value(SLOT), Fixed::from_units(15));
    }

    #[test]
    fn a_step_later_than_the_one_asked_for_jumps_to_its_time() {
        let mut animator = sliding();
        let asked = animator.step(ms(20), Fixed::ONE).unwrap();
        assert!(asked < ms(60));

        animator.step(ms(600), Fixed::ONE);

        assert_eq!(
            animator.value(SLOT).round(),
            18,
            "where it is at 600, not where the steps in between would have taken it"
        );
    }

    #[test]
    fn a_step_sooner_than_asked_for_does_no_harm() {
        let mut once = sliding();
        let mut twice = sliding();
        once.step(ms(300), Fixed::ONE);

        twice.step(ms(290), Fixed::ONE);
        twice.step(ms(300), Fixed::ONE);

        assert_eq!(once.value(SLOT), twice.value(SLOT));
    }

    #[test]
    fn a_second_step_at_the_same_time_changes_nothing() {
        let mut animator = sliding();
        let first = animator.step(ms(300), Fixed::ONE);
        let value = animator.value(SLOT);

        assert_eq!(animator.step(ms(300), Fixed::ONE), first);
        assert_eq!(animator.value(SLOT), value);
    }

    #[test]
    fn time_does_not_go_back() {
        let mut animator = sliding();
        animator.step(ms(500), Fixed::ONE);

        animator.step(ms(100), Fixed::ONE);

        assert_eq!(animator.now(), ms(500));
        assert_eq!(animator.value(SLOT), Fixed::from_units(15));
    }

    #[test]
    fn nothing_is_asked_for_when_nothing_moves_and_after_it_ends() {
        let mut animator = Animator::new();
        animator.set(SLOT, Fixed::ONE);
        assert_eq!(
            animator.step(ms(10), Fixed::ONE),
            None,
            "nothing was started"
        );

        animator.animate(
            animator.now(),
            SLOT,
            Fixed::from_units(9),
            ms(100),
            Easing::Linear,
        );
        assert!(animator.step(ms(20), Fixed::ONE).is_some());
        assert_eq!(animator.step(ms(500), Fixed::ONE), None, "it is over");
        assert!(!animator.is_moving());
        assert_eq!(animator.value(SLOT), Fixed::from_units(9));
    }

    #[test]
    fn a_wake_is_not_asked_for_sooner_than_the_gap_after_the_step() {
        let mut animator = Animator::new();
        animator.set(SLOT, Fixed::ZERO);
        // A thousand columns in a second changes every millisecond
        animator.animate(
            animator.now(),
            SLOT,
            Fixed::from_units(1000),
            ms(1000),
            Easing::Linear,
        );

        let next = animator.step(ms(100), Fixed::ONE).unwrap();

        assert!(next >= ms(100) + MIN_GAP);

        let mut quick = Animator::with_min_gap(Duration::from_millis(1));
        quick.set(SLOT, Fixed::ZERO);
        quick.animate(
            quick.now(),
            SLOT,
            Fixed::from_units(1000),
            ms(1000),
            Easing::Linear,
        );
        assert!(
            quick.step(ms(100), Fixed::ONE).unwrap() < next,
            "a shorter gap asks sooner"
        );
    }

    #[test]
    fn a_motion_moved_to_another_target_goes_on_from_where_it_is() {
        let mut animator = sliding();
        animator.step(ms(500), Fixed::ONE);

        animator.animate(animator.now(), SLOT, Fixed::ZERO, ms(1000), Easing::Linear);

        assert_eq!(animator.value(SLOT), Fixed::from_units(15), "no jump");
        animator.step(ms(1000), Fixed::ONE);
        assert_eq!(
            animator.value(SLOT),
            Fixed::from_raw(Fixed::from_units(15).raw() / 2),
            "half way back after half of the new second"
        );
    }

    #[test]
    fn several_values_are_asked_for_at_the_soonest_of_them() {
        let mut animator = Animator::new();
        let (slow, quick) = (Id::new(1), Id::new(2));
        animator.set(slow, Fixed::ZERO);
        animator.set(quick, Fixed::ZERO);
        animator.animate(
            animator.now(),
            slow,
            Fixed::from_units(10),
            ms(1000),
            Easing::Linear,
        );
        animator.animate(
            animator.now(),
            quick,
            Fixed::from_units(100),
            ms(1000),
            Easing::Linear,
        );

        let both = animator.step(ms(0), Fixed::ONE).unwrap();
        let mut alone = Animator::new();
        alone.set(slow, Fixed::ZERO);
        alone.animate(
            alone.now(),
            slow,
            Fixed::from_units(10),
            ms(1000),
            Easing::Linear,
        );

        assert!(both < alone.step(ms(0), Fixed::ONE).unwrap());
    }

    #[test]
    fn a_value_that_is_not_held_starts_where_it_is_going() {
        let mut animator = Animator::new();

        animator.animate(
            animator.now(),
            SLOT,
            Fixed::from_units(4),
            ms(100),
            Easing::Linear,
        );

        assert_eq!(animator.value(SLOT), Fixed::from_units(4));
        assert!(!animator.is_moving());
    }

    #[test]
    fn a_motion_that_shows_nothing_new_is_still_stepped_at_its_end() {
        let mut animator = Animator::new();
        let id = Id::new(1);
        animator.set(id, Fixed::ZERO);
        // Under half a step, so it never shows as another step
        let to = Fixed::from_raw(Fixed::ONE.raw() / 4);
        animator.animate(
            animator.now(),
            id,
            to,
            Duration::from_millis(100),
            Easing::Linear,
        );

        let wake = animator.step(Duration::ZERO, Fixed::ONE);
        assert_eq!(wake, Some(Duration::from_millis(100)));

        assert_eq!(animator.step(Duration::from_millis(100), Fixed::ONE), None);
        assert_eq!(animator.value(id), to);
        assert!(!animator.is_moving());
    }

    #[test]
    fn a_motion_started_later_than_the_last_step_turns_from_where_it_is_then() {
        let mut animator = Animator::new();
        animator.set(SLOT, Fixed::ZERO);
        animator.animate(
            ms(0),
            SLOT,
            Fixed::from_units(100),
            ms(1000),
            Easing::Linear,
        );
        animator.step(ms(100), Fixed::ONE);

        // At 500 ms it is half way, though the last step was at 100 ms
        animator.animate(ms(500), SLOT, Fixed::ZERO, ms(1000), Easing::Linear);
        animator.step(ms(500), Fixed::ONE);

        assert_eq!(
            animator.value(SLOT),
            Fixed::from_units(50),
            "it didn't jump"
        );
    }
}
