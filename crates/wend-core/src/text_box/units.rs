//! Between the cells a text box is drawn in and the units `wend-ui` places boxes in, where a cell
//! is a unit on both axes.

use az::SaturatingAs;
use wend_term::frame::{Area, Rect};
use wend_ui::Fixed;

pub(super) fn from_cells(cells: u16) -> Fixed {
    Fixed::from_units(i32::from(cells))
}

pub(super) fn from_rect(rect: Rect) -> wend_ui::Rect {
    wend_ui::Rect::new(
        from_cells(rect.col),
        from_cells(rect.row),
        from_cells(rect.area.cols),
        from_cells(rect.area.rows),
    )
}

/// The cells `rect` covers.
pub(super) fn to_rect(rect: wend_ui::Rect) -> Rect {
    let snapped = wend_ui::snap(rect, Fixed::ONE);
    Rect::new(
        snapped.left.saturating_as(),
        snapped.top.saturating_as(),
        Area::new(
            snapped.width.saturating_as(),
            snapped.height.saturating_as(),
        ),
    )
}
