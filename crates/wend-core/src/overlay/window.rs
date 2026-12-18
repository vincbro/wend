//! Where a window that takes a share of the screen is.

use wend_term::units;
use wend_ui::{Align, Id, Insets, Layout, Size, Spec};

use crate::frame::{Area, Rect};

const WINDOW: Id = Id::new(1);
const INSIDE: Id = Id::new(2);

/// How much of the screen a window takes on each axis, in percent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Share {
    pub(crate) cols: u8,
    pub(crate) rows: u8,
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
    fn a_share_and_what_is_spare_around_it_round_down() {
        check(
            Area::new(99, 39),
            Rect::new(10, 6, Area::new(79, 27)),
            Rect::new(11, 7, Area::new(77, 25)),
        );
    }
}
