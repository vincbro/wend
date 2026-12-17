use std::{
    fmt,
    ops::{Add, Neg, Sub},
};

use az::SaturatingAs;

const FRACTION_BITS: u32 = 8;
const UNIT: i32 = 1 << FRACTION_BITS;

/// The most progress a motion makes, which is a whole of it, as a number in 16 bits of fraction.
pub(crate) const WHOLE: u32 = 1 << 16;

/// A number of units with eight bits of fraction. It saturates where a float would lose its
/// precision, and it is the same on every machine, so what is made of it can be tested exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Fixed(i32);

impl Fixed {
    pub const ZERO: Self = Self(0);
    /// One unit.
    pub const ONE: Self = Self(UNIT);
    pub const MAX: Self = Self(i32::MAX);
    pub const MIN: Self = Self(i32::MIN);

    /// A whole number of units, which saturates when it is too many.
    #[must_use]
    pub const fn from_units(units: i32) -> Self {
        Self(units.saturating_mul(UNIT))
    }

    /// A number of 256ths of a unit.
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        Self(raw)
    }

    /// The number of 256ths of a unit.
    #[must_use]
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// The whole units below it, which for a negative number is the one further from zero.
    #[must_use]
    pub const fn floor(self) -> i32 {
        self.0 >> FRACTION_BITS
    }

    /// Half of it, in whole units rounded down. What is centered by it lands on a whole unit,
    /// where half a unit would be rounded up to the next one when it is drawn.
    pub(crate) const fn half_in_units(self) -> Self {
        Self::from_units(self.0.div_euclid(2 * UNIT))
    }

    /// The nearest whole number of units, with a half going up.
    #[must_use]
    pub fn round(self) -> i32 {
        self.in_steps(Self::ONE)
    }

    /// How many steps of `step` it is, to the nearest and with a half going up. A step that
    /// isn't more than nothing counts as a unit.
    #[must_use]
    pub fn in_steps(self, step: Self) -> i32 {
        let step = i64::from(if step.0 > 0 { step.0 } else { UNIT });
        (i64::from(self.0) * 2 + step)
            .div_euclid(step * 2)
            .saturating_as()
    }

    /// This many times over, which saturates when it is too many.
    #[must_use]
    pub const fn times(self, count: i32) -> Self {
        Self(self.0.saturating_mul(count))
    }

    /// The smaller of the two.
    #[must_use]
    pub const fn min(self, other: Self) -> Self {
        if self.0 < other.0 { self } else { other }
    }

    /// The larger of the two.
    #[must_use]
    pub const fn max(self, other: Self) -> Self {
        if self.0 > other.0 { self } else { other }
    }

    /// The number `progress` of the way from this one to `to`, where progress is in 16 bits of
    /// fraction and a whole of it is the end.
    #[must_use]
    pub fn lerp(self, to: Self, progress: u32) -> Self {
        let span = i64::from(to.0) - i64::from(self.0);
        let moved = (span * i64::from(progress)).div_euclid(i64::from(WHOLE));
        Self((i64::from(self.0) + moved).saturating_as())
    }
}

impl Add for Fixed {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
}

impl Sub for Fixed {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self(self.0.saturating_sub(other.0))
    }
}

impl Neg for Fixed {
    type Output = Self;

    fn neg(self) -> Self {
        Self(self.0.saturating_neg())
    }
}

impl fmt::Display for Fixed {
    /// The number with two digits of fraction, cut and not rounded.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let magnitude = self.0.unsigned_abs();
        let hundredths = (magnitude % UNIT.unsigned_abs()) * 100 / UNIT.unsigned_abs();
        write!(f, "{sign}{}.{hundredths:02}", magnitude >> FRACTION_BITS)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn units_and_their_fraction() {
        assert_eq!(Fixed::from_units(3).raw(), 3 * 256);
        assert_eq!(Fixed::from_raw(3 * 256 + 128).floor(), 3);
        assert_eq!(
            Fixed::from_raw(-1).floor(),
            -1,
            "below zero floors away from it"
        );
    }

    #[test]
    fn rounding_sends_a_half_up() {
        assert_eq!(Fixed::from_raw(128).round(), 1, "0.5 goes up");
        assert_eq!(Fixed::from_raw(127).round(), 0);
        assert_eq!(
            Fixed::from_raw(-128).round(),
            0,
            "-0.5 goes up too, to zero"
        );
        assert_eq!(Fixed::from_raw(-129).round(), -1);
    }

    #[test]
    fn steps_of_another_size_than_a_unit() {
        let two = Fixed::from_units(2);
        assert_eq!(Fixed::from_units(5).in_steps(two), 3, "2.5 steps goes up");
        assert_eq!(Fixed::from_units(4).in_steps(two), 2);
        assert_eq!(
            Fixed::from_units(3).in_steps(Fixed::ZERO),
            3,
            "a step of nothing is a unit"
        );
    }

    #[test]
    fn lerp_goes_from_one_end_to_the_other() {
        let from = Fixed::from_units(10);
        let to = Fixed::from_units(20);

        assert_eq!(from.lerp(to, 0), from);
        assert_eq!(from.lerp(to, WHOLE), to);
        assert_eq!(from.lerp(to, WHOLE / 2), Fixed::from_units(15));
        assert_eq!(to.lerp(from, WHOLE / 2), Fixed::from_units(15), "and back");
    }

    #[test]
    fn arithmetic_saturates() {
        assert_eq!(Fixed::MAX + Fixed::ONE, Fixed::MAX);
        assert_eq!(Fixed::MIN - Fixed::ONE, Fixed::MIN);
        assert_eq!(-Fixed::MIN, Fixed::MAX);
        assert_eq!(Fixed::from_units(i32::MAX), Fixed::MAX);
    }

    #[test]
    fn it_is_shown_with_two_digits() {
        assert_eq!(Fixed::from_raw(3 * 256 + 64).to_string(), "3.25");
        assert_eq!(Fixed::from_raw(-(256 + 128)).to_string(), "-1.50");
        assert_eq!(Fixed::ZERO.to_string(), "0.00");
    }

    proptest! {
        #[test]
        fn rounding_is_within_half_a_unit(raw in any::<i32>()) {
            let value = Fixed::from_raw(raw);
            let distance = (i64::from(raw) - i64::from(Fixed::from_units(value.round()).raw())).abs();
            // The saturated ends of the range are further from a whole number than that
            prop_assume!(raw.abs() < i32::MAX - 256);
            prop_assert!(distance <= 128);
        }

        #[test]
        fn lerp_stays_between_its_ends(from in any::<i32>(), to in any::<i32>(), progress in 0..=WHOLE) {
            let (from, to) = (Fixed::from_raw(from), Fixed::from_raw(to));
            let between = from.lerp(to, progress);
            prop_assert!(between >= from.min(to) && between <= from.max(to));
        }
    }
}
