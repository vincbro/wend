//! Between the cells the editor draws in and the units `wend-ui` lays out in, one unit to a cell.

use az::SaturatingAs;
use wend_ui::{Fixed, snap};

use crate::frame::{Area, Rect};

pub(crate) fn of(cells: u16) -> Fixed {
    Fixed::from_units(i32::from(cells))
}

pub(crate) fn to_units(cells: Rect) -> wend_ui::Rect {
    wend_ui::Rect::new(
        of(cells.col),
        of(cells.row),
        of(cells.area.cols),
        of(cells.area.rows),
    )
}

pub(crate) fn to_cells(rect: wend_ui::Rect) -> Rect {
    let snapped = snap(rect, Fixed::ONE);
    Rect::new(
        snapped.left.saturating_as(),
        snapped.top.saturating_as(),
        Area::new(
            snapped.width.saturating_as(),
            snapped.height.saturating_as(),
        ),
    )
}
