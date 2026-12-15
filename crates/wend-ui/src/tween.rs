use std::time::Duration;

use az::SaturatingAs;

use crate::{
    easing::Easing,
    fixed::{Fixed, WHOLE},
};

/// A value on its way from one number to another: where it starts and ends, the time it begins and
/// how long it takes, and how it is spread over that time.
///
/// What it is at a time is worked out from those alone, so it doesn't matter which times it has
/// been asked about before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tween {
    from: Fixed,
    to: Fixed,
    start: Duration,
    length: Duration,
    easing: Easing,
}

impl Tween {
    #[must_use]
    pub const fn new(
        from: Fixed,
        to: Fixed,
        start: Duration,
        length: Duration,
        easing: Easing,
    ) -> Self {
        Self {
            from,
            to,
            start,
            length,
            easing,
        }
    }

    /// When it begins.
    #[must_use]
    pub const fn start(&self) -> Duration {
        self.start
    }

    /// Where it ends up.
    #[must_use]
    pub const fn to(&self) -> Fixed {
        self.to
    }

    /// When it is over.
    #[must_use]
    pub fn end(&self) -> Duration {
        self.start.saturating_add(self.length)
    }

    #[must_use]
    pub fn is_finished(&self, now: Duration) -> bool {
        now >= self.end()
    }

    /// How much of its time has gone by `now`, as a number in 16 bits of fraction.
    fn progress(&self, now: Duration) -> u32 {
        if now >= self.end() {
            return WHOLE;
        }
        if now <= self.start {
            return 0;
        }
        let gone = now.saturating_sub(self.start).as_nanos();
        // After the start and before the end, so the length is more than nothing
        (gone * u128::from(WHOLE) / self.length.as_nanos()).saturating_as()
    }

    /// What it is at `now`: where it starts before then, and where it ends after.
    #[must_use]
    pub fn value(&self, now: Duration) -> Fixed {
        self.from
            .lerp(self.to, self.easing.apply(self.progress(now)))
    }

    /// The first moment after `now` that the value, counted in steps of `step`, is another number
    /// of them than it is at `now`. None when it stays that number until it ends.
    ///
    /// A step is what can be told apart, so nothing that shows is different before this time and
    /// something is at it.
    #[must_use]
    pub fn next_change(&self, now: Duration, step: Fixed) -> Option<Duration> {
        if now >= self.end() {
            return None;
        }
        let now_nanos: u64 = now.as_nanos().saturating_as();
        let steps_at = |nanos: u64| self.value(Duration::from_nanos(nanos)).in_steps(step);
        let current = steps_at(now_nanos);
        // It only goes one way, so if it ends where it is it was never anywhere else
        if self.to.in_steps(step) == current {
            return None;
        }
        // The last moment it is still the same number, and the first it is not
        let (mut same, mut other): (u64, u64) = (now_nanos, self.end().as_nanos().saturating_as());
        while other - same > 1 {
            let middle = same + (other - same) / 2;
            if steps_at(middle) == current {
                same = middle;
            } else {
                other = middle;
            }
        }
        Some(Duration::from_nanos(other))
    }
}

#[cfg(test)]
mod tests {
    use proptest::{collection, prelude::*};

    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn slide(easing: Easing) -> Tween {
        Tween::new(
            Fixed::ZERO,
            Fixed::from_units(30),
            ms(100),
            ms(1000),
            easing,
        )
    }

    #[test]
    fn it_stays_at_its_start_before_it_begins_and_at_its_end_after() {
        let tween = slide(Easing::Linear);

        assert_eq!(tween.value(ms(0)), Fixed::ZERO);
        assert_eq!(tween.value(ms(100)), Fixed::ZERO);
        assert_eq!(tween.value(ms(600)), Fixed::from_units(15));
        assert_eq!(tween.value(ms(1100)), Fixed::from_units(30));
        assert_eq!(tween.value(ms(9000)), Fixed::from_units(30));
    }

    #[test]
    fn a_motion_with_no_length_is_at_its_end() {
        let tween = Tween::new(
            Fixed::ZERO,
            Fixed::ONE,
            ms(5),
            Duration::ZERO,
            Easing::Linear,
        );

        assert_eq!(tween.value(ms(0)), Fixed::ZERO, "before it begins");
        assert_eq!(tween.value(ms(5)), Fixed::ONE);
        assert!(tween.is_finished(ms(5)));
        assert_eq!(
            tween.next_change(ms(0), Fixed::ONE),
            Some(ms(5)),
            "it jumps when it begins"
        );
        assert_eq!(tween.next_change(ms(5), Fixed::ONE), None);
    }

    #[test]
    fn thirty_columns_in_a_second_change_every_thirtieth_of_it() {
        let tween = slide(Easing::Linear);

        // The value reaches half a column, which rounds up to the first, a sixtieth in
        let first = tween.next_change(ms(100), Fixed::ONE).unwrap();
        assert!(
            first >= ms(116) && first <= ms(117),
            "half a column in is {first:?}"
        );
        // And the next change is one column later, a thirtieth on
        let second = tween.next_change(first, Fixed::ONE).unwrap();
        let gap = second.saturating_sub(first);
        assert!(gap >= ms(33) && gap <= ms(34), "a column later is {gap:?}");
    }

    #[test]
    fn nothing_is_asked_for_once_the_last_change_has_been_shown() {
        let tween = slide(Easing::Linear);
        let last = Fixed::from_units(30).raw() - 100;

        // Past the point that reaches the last step, the rest is too small to show
        let near_end = (0..1100)
            .map(ms)
            .find(|&time| tween.value(time).raw() >= last)
            .unwrap();
        assert_eq!(tween.next_change(near_end, Fixed::ONE), None);
    }

    #[test]
    fn a_larger_step_is_asked_for_less_often() {
        let tween = slide(Easing::Linear);

        let one = tween.next_change(ms(100), Fixed::ONE).unwrap();
        let three = tween.next_change(ms(100), Fixed::from_units(3)).unwrap();

        assert!(three > one);
    }

    proptest! {
        /// Between a step and the time it asks for, what shows doesn't change, and at that time
        /// it does. This is what makes a wake only when something would look different.
        #[test]
        fn nothing_shows_before_the_next_change_and_something_does_at_it(
            from in -20_000..20_000i32,
            to in -20_000..20_000i32,
            start in 0..2000u64,
            length in 1..3000u64,
            now in 0..6000u64,
            step in 128..2048i32,
            easing in 0..4usize,
            probes in collection::vec(0..1000u64, 8),
        ) {
            let easing = [Easing::Linear, Easing::EaseIn, Easing::EaseOut, Easing::EaseInOut][easing];
            let tween = Tween::new(Fixed::from_raw(from), Fixed::from_raw(to), ms(start), ms(length), easing);
            let step = Fixed::from_raw(step);
            let now = ms(now);
            let shown = |time| tween.value(time).in_steps(step);
            match tween.next_change(now, step) {
                Some(next) => {
                    prop_assert!(next > now);
                    prop_assert!(next <= tween.end());
                    prop_assert_ne!(shown(next), shown(now));
                    let span = next.saturating_sub(now).as_nanos();
                    for probe in probes {
                        let time = now + Duration::from_nanos((u128::from(probe) * (span - 1) / 1000).saturating_as());
                        prop_assert_eq!(shown(time), shown(now));
                    }
                }
                None => {
                    // Nothing shows until it is over
                    for probe in probes {
                        let time = now + ms(probe);
                        prop_assert_eq!(shown(time.min(tween.end())), shown(now));
                    }
                }
            }
        }
    }
}
