//! How big a box that floats is and where, once the rect it depends on is known.

use crate::{
    fixed::Fixed,
    id::Id,
    layout::{Align, Insets, Size, Source, Spec},
    rect::Rect,
};

/// Which side of what it depends on a floating box goes on.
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Beside(Side, Align),
    Inside {
        across: Align,
        down: Align,
        inset: Insets,
    },
}

/// How a floating box is placed against what it depends on.
///
/// `place` puts one box against a rect you already have. A box whose rect isn't known until
/// something else has been solved, or that another depends on, is a `Layout::float`.
///
/// It is never bigger than the room it has: a box that wants more shrinks. One that goes beside
/// takes the other side when it doesn't fit on the one asked for and there is more room there, and
/// so it never covers what it is beside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Float {
    place: Place,
}

impl Float {
    /// On `side` of it, lined up with its start, center or end along that side.
    #[must_use]
    pub const fn beside(side: Side, align: Align) -> Self {
        Self::new(Place::Beside(side, align))
    }

    /// Under it, lined up with where it begins.
    #[must_use]
    pub const fn below() -> Self {
        Self::beside(Side::Below, Align::Start)
    }

    /// Over it, lined up with where it begins.
    #[must_use]
    pub const fn above() -> Self {
        Self::beside(Side::Above, Align::Start)
    }

    /// Inside it, `inset` from its edges, where `across` and `down` say.
    #[must_use]
    pub const fn inside(across: Align, down: Align, inset: Insets) -> Self {
        Self::new(Place::Inside {
            across,
            down,
            inset,
        })
    }

    const fn new(place: Place) -> Self {
        Self { place }
    }

    /// Where the box `id`, sized by `spec`, goes against `on`, inside `within`. `source` is asked
    /// how big what is in `id` is, along a side that fits it. A rect with a negative size is
    /// taken as one with none.
    #[must_use]
    pub fn place(
        &self,
        id: Id,
        on: Rect,
        within: Rect,
        spec: &Spec,
        source: &mut impl Source,
    ) -> Rect {
        let (on, within) = (not_backwards(on), not_backwards(within));
        match self.place {
            Place::Beside(side @ (Side::Above | Side::Below), align) => {
                let on = clipped(on, within);
                let width = wanted_width(spec, id, within, source).min(within.width);
                let wanted = wanted_height(spec, id, width, within, source);
                let side = roomier(side, on, within, wanted);
                let height = wanted.min(room(on, within, side));
                let top = if side == Side::Above {
                    on.top - height
                } else {
                    on.bottom()
                };
                let left = lined_up(on.left, on.width, width, align);
                let left = kept_in(left, width, within.left, within.right());
                Rect::new(left, top, width, height)
            }
            Place::Beside(side @ (Side::Left | Side::Right), align) => {
                let on = clipped(on, within);
                let wanted = wanted_width(spec, id, within, source);
                let side = roomier(side, on, within, wanted);
                let width = wanted.min(room(on, within, side));
                let height = wanted_height(spec, id, width, within, source).min(within.height);
                let left = if side == Side::Left {
                    on.left - width
                } else {
                    on.right()
                };
                let top = lined_up(on.top, on.height, height, align);
                let top = kept_in(top, height, within.top, within.bottom());
                Rect::new(left, top, width, height)
            }
            Place::Inside {
                across,
                down,
                inset,
            } => {
                let inner = Rect::new(
                    on.left + inset.left,
                    on.top + inset.top,
                    (on.width - inset.left - inset.right).max(Fixed::ZERO),
                    (on.height - inset.top - inset.bottom).max(Fixed::ZERO),
                );
                let inner = clipped(inner, within);
                let width = wanted_width(spec, id, inner, source).min(inner.width);
                let height = wanted_height(spec, id, width, inner, source).min(inner.height);
                Rect::new(
                    inner.left + across.offset(inner.width, width),
                    inner.top + down.offset(inner.height, height),
                    width,
                    height,
                )
            }
        }
    }
}

fn not_backwards(rect: Rect) -> Rect {
    Rect {
        width: rect.width.max(Fixed::ZERO),
        height: rect.height.max(Fixed::ZERO),
        ..rect
    }
}

fn wanted_width(spec: &Spec, id: Id, room: Rect, source: &mut impl Source) -> Fixed {
    wanted(spec.width, room.width, || {
        source.width(id) + spec.padding.left + spec.padding.right
    })
}

fn wanted_height(spec: &Spec, id: Id, width: Fixed, room: Rect, source: &mut impl Source) -> Fixed {
    let padding = spec.padding;
    wanted(spec.height, room.height, || {
        let inside = (width - padding.left - padding.right).max(Fixed::ZERO);
        source.height(id, inside) + padding.top + padding.bottom
    })
}

/// How long a side sized by `size` would be with all the room there is, a percent being of `room`.
/// `content` is only asked for a side that fits what is in it.
fn wanted(size: Size, room: Fixed, content: impl FnOnce() -> Fixed) -> Fixed {
    let wanted = match size {
        Size::Fixed(size) => size,
        Size::Fit { .. } | Size::Shrink { .. } => size.clamp(content()),
        Size::Grow { .. } => size.clamp(Fixed::MAX),
        Size::Percent(_) => size.percent_of(room).unwrap_or_default(),
    };
    wanted.max(Fixed::ZERO)
}

/// `side`, or the one across from it when `wanted` doesn't fit on `side` and there is more room
/// there.
fn roomier(side: Side, on: Rect, within: Rect, wanted: Fixed) -> Side {
    let here = room(on, within, side);
    if here < wanted && room(on, within, side.opposite()) > here {
        side.opposite()
    } else {
        side
    }
}

/// How much room there is on `side` of `on`, which is inside `within`.
fn room(on: Rect, within: Rect, side: Side) -> Fixed {
    match side {
        Side::Above => on.top - within.top,
        Side::Below => within.bottom() - on.bottom(),
        Side::Left => on.left - within.left,
        Side::Right => within.right() - on.right(),
    }
}

/// `rect` with each of its edges moved into `within`.
fn clipped(rect: Rect, within: Rect) -> Rect {
    let across = |at: Fixed| at.max(within.left).min(within.right());
    let down = |at: Fixed| at.max(within.top).min(within.bottom());
    let (left, top) = (across(rect.left), down(rect.top));
    Rect::new(
        left,
        top,
        across(rect.right()) - left,
        down(rect.bottom()) - top,
    )
}

/// Where a box of `extent` begins along a side that is `length` long and begins at `start`, lined
/// up by `align`. It is before `start` for a box that is longer than the side.
fn lined_up(start: Fixed, length: Fixed, extent: Fixed, align: Align) -> Fixed {
    let spare = length - extent;
    match align {
        Align::Start => start,
        Align::Center => start + spare.half_in_units(),
        Align::End => start + spare,
    }
}

/// Where a box of `extent`, which is no longer than from `from` to `to`, begins once it is
/// between them.
fn kept_in(start: Fixed, extent: Fixed, from: Fixed, to: Fixed) -> Fixed {
    start.min(to - extent).max(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(left: i32, top: i32, width: i32, height: i32) -> Rect {
        Rect::new(
            Fixed::from_units(left),
            Fixed::from_units(top),
            Fixed::from_units(width),
            Fixed::from_units(height),
        )
    }

    /// Checks where a box that wants `width` by `height` goes against `on`, on a screen of 80 by
    /// 24.
    #[track_caller]
    fn check(float: Float, on: Rect, (width, height): (i32, i32), expected: Rect) {
        let spec = Spec::row().size(Size::units(width), Size::units(height));
        let at = float.place(Id::new(0), on, units(0, 0, 80, 24), &spec, &mut ());
        assert_eq!(at, expected);
    }

    #[test]
    fn a_box_goes_under_its_target_lined_up_with_the_start() {
        check(
            Float::below(),
            units(10, 5, 6, 1),
            (12, 4),
            units(10, 6, 12, 4),
        );
    }

    #[test]
    fn a_box_can_be_lined_up_with_the_end() {
        let float = Float::beside(Side::Below, Align::End);
        check(float, units(20, 5, 10, 1), (4, 2), units(26, 6, 4, 2));
    }

    #[test]
    fn a_box_can_be_lined_up_with_the_middle() {
        let float = Float::beside(Side::Below, Align::Center);
        check(float, units(20, 5, 10, 1), (4, 2), units(23, 6, 4, 2));
    }

    #[test]
    fn a_box_can_be_a_percent_of_what_it_is_kept_within() {
        let spec = Spec::row().size(Size::Percent(50), Size::Percent(25));
        let screen = units(0, 0, 80, 24);
        let at = Float::below().place(Id::new(0), units(10, 5, 6, 1), screen, &spec, &mut ());
        assert_eq!(at, units(10, 6, 40, 6));
    }

    #[test]
    fn a_box_goes_to_the_right_of_its_target() {
        let float = Float::beside(Side::Right, Align::Start);
        check(float, units(10, 5, 6, 3), (8, 2), units(16, 5, 8, 2));
    }

    #[test]
    fn a_box_goes_to_the_left_of_its_target() {
        let float = Float::beside(Side::Left, Align::Start);
        check(float, units(10, 5, 6, 3), (8, 2), units(2, 5, 8, 2));
    }

    #[test]
    fn a_box_that_does_not_fit_below_goes_above_when_there_is_more_room() {
        check(
            Float::below(),
            units(10, 20, 6, 1),
            (12, 6),
            units(10, 14, 12, 6),
        );
    }

    #[test]
    fn a_box_that_fits_on_neither_side_shrinks_and_leaves_its_target_uncovered() {
        check(
            Float::below(),
            units(12, 10, 1, 1),
            (40, 15),
            units(12, 11, 40, 13),
        );
    }

    #[test]
    fn a_box_beside_its_target_shrinks_to_the_room_there() {
        let float = Float::beside(Side::Right, Align::Start);
        check(float, units(30, 5, 10, 1), (60, 2), units(40, 5, 40, 2));
    }

    #[test]
    fn a_box_is_moved_in_from_the_edge_of_the_room() {
        check(
            Float::below(),
            units(76, 5, 3, 1),
            (12, 2),
            units(68, 6, 12, 2),
        );
    }

    #[test]
    fn a_box_wider_than_the_room_shrinks_to_it() {
        check(
            Float::below(),
            units(5, 5, 2, 1),
            (100, 4),
            units(0, 6, 80, 4),
        );
    }

    #[test]
    fn a_box_against_a_target_outside_the_room_is_still_inside_it() {
        check(
            Float::above(),
            units(10, 40, 6, 1),
            (12, 4),
            units(10, 20, 12, 4),
        );
    }

    #[test]
    fn a_box_inside_its_target_keeps_its_inset() {
        let float = Float::inside(Align::Start, Align::End, Insets::all(Fixed::ONE));
        check(float, units(12, 11, 40, 13), (38, 1), units(13, 22, 38, 1));
    }

    #[test]
    fn a_rect_with_a_negative_size_is_taken_as_one_with_none() {
        let spec = Spec::row().size(Size::units(5), Size::units(3));
        let screen = units(0, 0, 80, 24);
        let below = |on, within| Float::below().place(Id::new(0), on, within, &spec, &mut ());

        assert_eq!(below(units(10, 10, -4, -2), screen), units(10, 10, 5, 3));
        assert_eq!(
            below(units(10, 10, 1, 1), units(8, 8, -6, -6)),
            units(8, 8, 0, 0)
        );
    }

    #[test]
    fn a_box_inside_a_target_with_no_room_for_the_inset_has_no_size() {
        let float = Float::inside(Align::Start, Align::Start, Insets::all(Fixed::ONE));
        check(float, units(12, 11, 1, 1), (38, 1), units(13, 12, 0, 0));
    }
}
