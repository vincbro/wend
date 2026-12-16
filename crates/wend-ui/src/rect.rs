use az::SaturatingAs;

use crate::fixed::Fixed;

/// A rect of units: where its top left corner is, and how big it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: Fixed,
    pub top: Fixed,
    pub width: Fixed,
    pub height: Fixed,
}

impl Rect {
    #[must_use]
    pub const fn new(left: Fixed, top: Fixed, width: Fixed, height: Fixed) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }

    /// The column after the last of the rect, which the next rect begins at.
    #[must_use]
    pub fn right(&self) -> Fixed {
        self.left + self.width
    }

    /// The row after the last of the rect.
    #[must_use]
    pub fn bottom(&self) -> Fixed {
        self.top + self.height
    }
}

/// Where a rect is on a grid, in whole steps of it. The corner can be above or to the left of
/// the grid, as a rect is that on its way in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Snapped {
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

impl Snapped {
    /// Whether every step of the grid that `other` covers is one this covers.
    #[must_use]
    pub fn contains(&self, other: &Self) -> bool {
        let end = |start: i32, length: u32| i64::from(start) + i64::from(length);
        let is_empty = other.width == 0 || other.height == 0;
        is_empty
            || (self.left <= other.left
                && self.top <= other.top
                && end(other.left, other.width) <= end(self.left, self.width)
                && end(other.top, other.height) <= end(self.top, self.height))
    }

    /// Whether the two share a step of the grid. One with no width or height shares none.
    #[must_use]
    pub fn intersects(&self, other: &Self) -> bool {
        let end = |start: i32, length: u32| i64::from(start) + i64::from(length);
        self.width > 0
            && self.height > 0
            && other.width > 0
            && other.height > 0
            && i64::from(self.left) < end(other.left, other.width)
            && i64::from(other.left) < end(self.left, self.width)
            && i64::from(self.top) < end(other.top, other.height)
            && i64::from(other.top) < end(self.top, self.height)
    }
}

/// Puts `rect` on a grid whose steps are `step` units, which rounds its edges, so rects that share
/// an edge in units still share it on the grid. A rect that is a whole number of steps wide keeps
/// that width wherever it is.
#[must_use]
pub fn snap(rect: Rect, step: Fixed) -> Snapped {
    let (left, top) = (rect.left.in_steps(step), rect.top.in_steps(step));
    let (right, bottom) = (rect.right().in_steps(step), rect.bottom().in_steps(step));
    Snapped {
        left,
        top,
        width: right.saturating_sub(left).max(0).saturating_as(),
        height: bottom.saturating_sub(top).max(0).saturating_as(),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn units(left: i32, top: i32, width: i32, height: i32) -> Rect {
        Rect::new(
            Fixed::from_units(left),
            Fixed::from_units(top),
            Fixed::from_units(width),
            Fixed::from_units(height),
        )
    }

    #[track_caller]
    fn check_contains(other: (i32, i32, i32, i32), expected: bool) {
        let cells = |(left, top, width, height)| snap(units(left, top, width, height), Fixed::ONE);
        assert_eq!(cells((2, 2, 6, 4)).contains(&cells(other)), expected);
    }

    #[test]
    fn a_rect_contains_one_that_is_the_same() {
        check_contains((2, 2, 6, 4), true);
    }

    #[test]
    fn a_rect_contains_one_that_is_inside_it() {
        check_contains((3, 3, 2, 2), true);
    }

    #[test]
    fn a_rect_does_not_contain_one_that_reaches_past_any_side() {
        check_contains((1, 2, 6, 4), false);
        check_contains((2, 1, 6, 4), false);
        check_contains((2, 2, 7, 4), false);
        check_contains((2, 2, 6, 5), false);
    }

    #[test]
    fn a_rect_does_not_contain_one_that_is_shifted() {
        check_contains((5, 2, 6, 4), false);
    }

    #[test]
    fn a_rect_contains_one_that_covers_nothing() {
        check_contains((50, 50, 0, 4), true);
        check_contains((50, 50, 6, 0), true);
    }

    #[test]
    fn a_rect_of_whole_units_lands_on_the_cells_it_covers() {
        let snapped = snap(units(3, 2, 10, 4), Fixed::ONE);

        assert_eq!(
            snapped,
            Snapped {
                left: 3,
                top: 2,
                width: 10,
                height: 4
            }
        );
    }

    #[test]
    fn a_rect_that_goes_in_from_the_left_has_a_corner_before_the_grid() {
        let snapped = snap(units(-6, 0, 10, 1), Fixed::ONE);

        assert_eq!((snapped.left, snapped.width), (-6, 10));
    }

    #[test]
    fn a_step_of_two_units_halves_what_it_covers() {
        let snapped = snap(units(4, 2, 8, 4), Fixed::from_units(2));

        assert_eq!(
            snapped,
            Snapped {
                left: 2,
                top: 1,
                width: 4,
                height: 2
            }
        );
    }

    #[test]
    fn a_rect_with_no_size_or_a_negative_one_covers_nothing() {
        assert_eq!(snap(units(3, 3, 0, 0), Fixed::ONE).width, 0);
        assert_eq!(snap(units(3, 3, -4, -4), Fixed::ONE).height, 0);
    }

    #[test]
    fn rects_that_only_touch_or_are_empty_share_nothing() {
        let one = snap(units(0, 0, 4, 2), Fixed::ONE);

        assert!(one.intersects(&snap(units(3, 1, 4, 2), Fixed::ONE)));
        assert!(
            !one.intersects(&snap(units(4, 0, 4, 2), Fixed::ONE)),
            "side by side"
        );
        assert!(
            !one.intersects(&snap(units(1, 1, 0, 0), Fixed::ONE)),
            "empty"
        );
    }

    proptest! {
        /// Two rects side by side in units are side by side on the grid, with no cell between
        /// them and none in both, wherever the edge between them falls.
        #[test]
        fn rects_that_share_an_edge_share_it_on_the_grid(
            left in -4000..4000i32,
            first in 0..3000i32,
            second in 0..3000i32,
            step in 128..1024i32,
        ) {
            let step = Fixed::from_raw(step);
            let row = |left: Fixed, width: Fixed| Rect::new(left, Fixed::ZERO, width, Fixed::ONE);
            let (left, first, second) = (
                Fixed::from_raw(left),
                Fixed::from_raw(first),
                Fixed::from_raw(second),
            );
            let one = snap(row(left, first), step);
            let two = snap(row(left + first, second), step);

            let end = i64::from(one.left) + i64::from(one.width);
            prop_assert_eq!(end, i64::from(two.left));
        }

        /// A rect that is a whole number of steps wide is that wide on the grid, however far in
        /// between steps it is.
        #[test]
        fn a_whole_width_is_kept_at_every_position(
            left in -100_000..100_000i32,
            steps in 0..200i32,
        ) {
            let width = Fixed::from_units(steps);
            let rect = Rect::new(Fixed::from_raw(left), Fixed::ZERO, width, Fixed::ONE);

            prop_assert_eq!(snap(rect, Fixed::ONE).width, u32::try_from(steps).unwrap());
        }
    }
}
