use az::SaturatingAs;

use crate::fixed::WHOLE;

/// How a motion spreads over its time: all alike, or slow where it starts, where it ends, or at
/// both. None of them goes backwards or past its ends, which what is worked out from them relies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Easing {
    Linear,
    /// Slow at the start.
    EaseIn,
    /// Slow at the end.
    EaseOut,
    /// Slow at both ends.
    EaseInOut,
}

impl Easing {
    /// How far along the motion is once `progress` of its time has gone, both as a number in 16
    /// bits of fraction where a whole of it is the end.
    #[must_use]
    pub fn apply(self, progress: u32) -> u32 {
        let whole = u64::from(WHOLE);
        let time = u64::from(progress.min(WHOLE));
        let eased = match self {
            Self::Linear => time,
            Self::EaseIn => time * time / whole,
            Self::EaseOut => {
                let left = whole - time;
                whole - left * left / whole
            }
            // Three times the square, less twice the cube, divided once so that it never steps back
            Self::EaseInOut => time * time * (3 * whole - 2 * time) / (whole * whole),
        };
        eased.saturating_as()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const ALL: [Easing; 4] = [
        Easing::Linear,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::EaseInOut,
    ];

    #[test]
    fn every_easing_starts_at_nothing_and_ends_at_the_whole() {
        for easing in ALL {
            assert_eq!(easing.apply(0), 0, "{easing:?}");
            assert_eq!(easing.apply(WHOLE), WHOLE, "{easing:?}");
        }
    }

    #[test]
    fn ease_in_is_behind_and_ease_out_is_ahead_halfway() {
        let half = WHOLE / 2;

        assert!(Easing::EaseIn.apply(half) < half);
        assert!(Easing::EaseOut.apply(half) > half);
        assert_eq!(Easing::Linear.apply(half), half);
        assert_eq!(
            Easing::EaseInOut.apply(half),
            half,
            "and it is even at the middle"
        );
    }

    /// Every step of progress is looked at, since a rounding that steps back is one value in a
    /// few hundred and random pairs rarely land on it.
    #[test]
    fn no_easing_goes_backwards_at_any_step_of_progress() {
        for easing in ALL {
            for progress in 0..WHOLE {
                assert!(
                    easing.apply(progress) <= easing.apply(progress + 1),
                    "{easing:?} steps back at {progress}"
                );
            }
        }
    }

    proptest! {
        #[test]
        fn no_easing_goes_backwards(early in 0..=WHOLE, late in 0..=WHOLE) {
            let (early, late) = (early.min(late), early.max(late));
            for easing in ALL {
                prop_assert!(easing.apply(early) <= easing.apply(late), "{:?}", easing);
            }
        }
    }
}
