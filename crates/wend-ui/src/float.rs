//! Where a box that floats goes: by a box it is anchored to, and kept inside the room it has.

use crate::{
    fixed::Fixed,
    layout::{Align, Extent},
    rect::Rect,
};

/// Which side of the box it is anchored to a floating box goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Above,
    Below,
    Left,
    Right,
}

impl Side {
    const fn opposite(self) -> Self {
        match self {
            Self::Above => Self::Below,
            Self::Below => Self::Above,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }

    const fn is_vertical(self) -> bool {
        matches!(self, Self::Above | Self::Below)
    }
}

/// Where a floating box of `extent` goes by `target`, inside `within`.
///
/// It goes on `side` of the target, lined up with the target's start, center or end by `align`
/// along the side it is on. A box that doesn't fit there goes on the other side if there is more
/// room there, and one that still runs over the edges of `within` is moved back in, so it is
/// always shown as whole as the room lets it be. One that is bigger than `within` begins at
/// the start of it.
#[must_use]
pub fn float(target: Rect, extent: Extent, within: Rect, side: Side, align: Align) -> Rect {
    let side = if room(target, within, side) < needed(extent, side)
        && room(target, within, side.opposite()) > room(target, within, side)
    {
        side.opposite()
    } else {
        side
    };
    let (left, top) = match side {
        Side::Below => (across_left(target, extent, align), target.bottom()),
        Side::Above => (
            across_left(target, extent, align),
            target.top - extent.height,
        ),
        Side::Right => (target.right(), across_top(target, extent, align)),
        Side::Left => (
            target.left - extent.width,
            across_top(target, extent, align),
        ),
    };
    Rect::new(
        kept_in(left, extent.width, within.left, within.right()),
        kept_in(top, extent.height, within.top, within.bottom()),
        extent.width,
        extent.height,
    )
}

/// How much room there is on `side` of `target`, in `within`.
fn room(target: Rect, within: Rect, side: Side) -> Fixed {
    match side {
        Side::Above => target.top - within.top,
        Side::Below => within.bottom() - target.bottom(),
        Side::Left => target.left - within.left,
        Side::Right => within.right() - target.right(),
    }
}

/// How much room a box of `extent` needs on `side`.
fn needed(extent: Extent, side: Side) -> Fixed {
    if side.is_vertical() {
        extent.height
    } else {
        extent.width
    }
}

fn across_left(target: Rect, extent: Extent, align: Align) -> Fixed {
    lined_up(target.left, target.width, extent.width, align)
}

fn across_top(target: Rect, extent: Extent, align: Align) -> Fixed {
    lined_up(target.top, target.height, extent.height, align)
}

/// Where a box of `extent` begins along a side of `target` that is `length` long and begins at
/// `start`, lined up by `align`. It is before `start` for a box that is longer than the side.
fn lined_up(start: Fixed, length: Fixed, extent: Fixed, align: Align) -> Fixed {
    let spare = length - extent;
    match align {
        Align::Start => start,
        Align::Center => start + Fixed::from_raw(spare.raw() / 2),
        Align::End => start + spare,
    }
}

/// Where a box of `extent` that begins at `start` begins once it is inside `from` and `to`.
fn kept_in(start: Fixed, extent: Fixed, from: Fixed, to: Fixed) -> Fixed {
    start.min(to - extent).max(from)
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

    fn size(width: i32, height: i32) -> Extent {
        Extent::new(Fixed::from_units(width), Fixed::from_units(height))
    }

    const SCREEN: fn() -> Rect = || units(0, 0, 80, 24);

    #[test]
    fn a_box_goes_under_its_target_lined_up_with_the_start() {
        let at = float(
            units(10, 5, 6, 1),
            size(12, 4),
            SCREEN(),
            Side::Below,
            Align::Start,
        );

        assert_eq!(at, units(10, 6, 12, 4));
    }

    #[test]
    fn a_box_can_be_lined_up_with_the_end_or_the_middle() {
        let target = units(20, 5, 10, 1);

        let end = float(target, size(4, 2), SCREEN(), Side::Below, Align::End);
        let middle = float(target, size(4, 2), SCREEN(), Side::Below, Align::Center);

        assert_eq!(end.left, Fixed::from_units(26));
        assert_eq!(middle.left, Fixed::from_units(23));
    }

    #[test]
    fn a_box_goes_beside_its_target() {
        let target = units(10, 5, 6, 3);

        let right = float(target, size(8, 2), SCREEN(), Side::Right, Align::Start);
        let left = float(target, size(8, 2), SCREEN(), Side::Left, Align::Start);

        assert_eq!(right, units(16, 5, 8, 2));
        assert_eq!(left, units(2, 5, 8, 2));
    }

    #[test]
    fn a_box_that_does_not_fit_below_goes_above_when_there_is_room() {
        let at = float(
            units(10, 20, 6, 1),
            size(12, 6),
            SCREEN(),
            Side::Below,
            Align::Start,
        );

        assert_eq!(at, units(10, 14, 12, 6));
    }

    #[test]
    fn a_box_stays_on_its_side_when_the_other_has_no_more_room() {
        // 2 rows above and 2 below, so it stays above, and is moved down to fit
        let at = float(
            units(10, 2, 6, 1),
            size(12, 6),
            units(0, 0, 80, 5),
            Side::Above,
            Align::Start,
        );

        assert_eq!(at.top, Fixed::ZERO);
    }

    #[test]
    fn a_box_is_moved_in_from_the_edge_of_the_room() {
        let at = float(
            units(76, 5, 3, 1),
            size(12, 2),
            SCREEN(),
            Side::Below,
            Align::Start,
        );

        assert_eq!(at.right(), Fixed::from_units(80));
        assert_eq!(at.top, Fixed::from_units(6));
    }

    #[test]
    fn a_box_bigger_than_the_room_begins_at_its_start() {
        let at = float(
            units(5, 5, 2, 1),
            size(100, 40),
            SCREEN(),
            Side::Below,
            Align::Start,
        );

        assert_eq!((at.left, at.top), (Fixed::ZERO, Fixed::ZERO));
    }

    proptest! {
        /// A box that fits in the room is always wholly in it, wherever its target is.
        #[test]
        fn a_box_that_fits_is_always_inside(
            left in -20..100i32,
            top in -10..40i32,
            width in 0..30i32,
            height in 0..10i32,
            box_width in 0..80i32,
            box_height in 0..24i32,
            side in 0..4usize,
            align in 0..3usize,
        ) {
            let side = [Side::Above, Side::Below, Side::Left, Side::Right][side];
            let align = [Align::Start, Align::Center, Align::End][align];

            let at = float(
                units(left, top, width, height),
                size(box_width, box_height),
                SCREEN(),
                side,
                align,
            );

            let room = SCREEN();
            prop_assert!(at.left >= room.left && at.right() <= room.right());
            prop_assert!(at.top >= room.top && at.bottom() <= room.bottom());
            prop_assert_eq!((at.width, at.height), (Fixed::from_units(box_width), Fixed::from_units(box_height)));
        }
    }
}
