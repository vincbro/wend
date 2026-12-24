//! Where a window is, whether it takes a share of the screen or is as tall as what is in it.

use az::SaturatingAs;
use wend_term::{
    frame::{Area, Rect},
    units,
};
use wend_ui::{Align, Fixed, Id, Insets, Layout, Size, Source, Spec};

const WINDOW: Id = Id::new(1);
const INSIDE: Id = Id::new(2);

/// How much of the screen a window takes on each axis, in percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Share {
    pub(crate) cols: u8,
    pub(crate) rows: u8,
}

/// A window as tall as what is in it, up to `rows`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fitted {
    /// How wide it is, in percent of the screen.
    pub(crate) cols: u8,
    /// The most rows it takes, the border included. It is centered as tall as this, so its top
    /// edge stays where it is as it grows and shrinks.
    pub(crate) rows: u16,
}

/// How an overlay's window is sized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shape {
    Share(Share),
    Content(Fitted),
}

/// The rects of a window with a border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Parts {
    /// All of it, the border included.
    pub(super) window: Rect,
    /// What is left for what the window holds.
    pub(super) inside: Rect,
}

impl Parts {
    /// The parts of a window that takes `share` of `bounds`, at the middle of it. It is laid out
    /// in `layout`, whatever was there before, so that the memory of one is reused.
    pub(super) fn of(layout: &mut Layout, bounds: Rect, share: Share) -> Self {
        layout.clear();
        let screen = Spec::column().size(Size::GROW, Size::GROW);
        layout.open(None, screen.main(Align::Center).cross(Align::Center));
        let size = Spec::column().size(Size::Percent(share.cols), Size::Percent(share.rows));
        let border = Insets::all(units::CELL);
        layout.open(Some(WINDOW), size.padding(border));
        layout.leaf(INSIDE, Spec::row().size(Size::GROW, Size::GROW));
        layout.close();
        layout.close();
        layout.solve(units::to_units(bounds), &mut ());
        let none = Rect::new(bounds.col, bounds.row, Area::new(0, 0));
        let cells = |id| layout.rect(id).map_or(none, units::to_cells);
        Self {
            window: cells(WINDOW),
            inside: cells(INSIDE),
        }
    }
}

/// Asks for how tall what is in a window is.
struct Measure<'a> {
    rows: &'a mut dyn FnMut(u16, u16) -> u16,
    /// The most rows it may take, the border left out.
    most: u16,
}

impl Source for Measure<'_> {
    fn width(&mut self, _id: Id) -> Fixed {
        Fixed::ZERO
    }

    fn height(&mut self, _id: Id, width: Fixed) -> Fixed {
        let rows = (self.rows)(width.floor().saturating_as(), self.most);
        Fixed::from_units(i32::from(rows))
    }
}

impl Parts {
    /// The parts of a window `fitted` wide, as tall as `rows` says its inside is for the columns
    /// it has and the most it may take, at the middle of `bounds`.
    pub(super) fn fitted(
        layout: &mut Layout,
        bounds: Rect,
        fitted: Fitted,
        rows: &mut dyn FnMut(u16, u16) -> u16,
    ) -> Self {
        let room = fitted.rows.min(bounds.area.rows);
        layout.clear();
        let screen = Spec::column().size(Size::GROW, Size::GROW);
        layout.open(None, screen.main(Align::Center).cross(Align::Center));
        let tall = Size::units(i32::from(room));
        layout.open(None, Spec::column().size(Size::Percent(fitted.cols), tall));
        let up_to_room = Size::Shrink {
            min: Fixed::ZERO,
            max: Fixed::MAX,
        };
        let border = Insets::all(units::CELL);
        let window = Spec::column().size(Size::GROW, up_to_room).padding(border);
        layout.open(Some(WINDOW), window);
        layout.leaf(INSIDE, Spec::row().size(Size::GROW, Size::FIT));
        layout.close();
        layout.close();
        layout.close();
        let mut measure = Measure {
            rows,
            most: room.saturating_sub(2),
        };
        layout.solve(units::to_units(bounds), &mut measure);
        let none = Rect::new(bounds.col, bounds.row, Area::new(0, 0));
        let cells = |id| layout.rect(id).map_or(none, units::to_cells);
        Self {
            window: cells(WINDOW),
            inside: cells(INSIDE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(area: Area, window: Rect, inside: Rect) {
        let share = Share { cols: 80, rows: 70 };
        let parts = Parts::of(&mut Layout::new(), Rect::new(0, 0, area), share);
        assert_eq!(parts, Parts { window, inside });
    }

    #[test]
    fn a_window_is_its_share_at_the_middle_with_the_inside_in_its_border() {
        check(
            Area::new(100, 40),
            Rect::new(10, 6, Area::new(80, 28)),
            Rect::new(11, 7, Area::new(78, 26)),
        );
    }

    #[test]
    fn a_fitted_window_is_as_tall_as_its_inside_with_its_top_where_the_full_height_has_it() {
        let fitted = Fitted { cols: 50, rows: 10 };
        let bounds = Rect::new(0, 0, Area::new(100, 40));
        let mut layout = Layout::new();
        let tall = Parts::fitted(&mut layout, bounds, fitted, &mut |cols, most| {
            assert_eq!((cols, most), (48, 8));
            3
        });
        assert_eq!(tall.window, Rect::new(25, 15, Area::new(50, 5)));
        assert_eq!(tall.inside, Rect::new(26, 16, Area::new(48, 3)));
        let full = Parts::fitted(&mut layout, bounds, fitted, &mut |_, most| most);
        assert_eq!(full.window, Rect::new(25, 15, Area::new(50, 10)));
    }

    #[test]
    fn a_share_and_what_is_spare_around_it_round_down() {
        check(
            Area::new(99, 39),
            Rect::new(10, 6, Area::new(79, 27)),
            Rect::new(11, 7, Area::new(77, 25)),
        );
    }
}
