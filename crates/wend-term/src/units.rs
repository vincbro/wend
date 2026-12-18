//! Between `wend-ui`'s units and the cells of a frame, one unit to a cell. `wend-ui` knows of no
//! cells, so this is on the terminal's side.

use wend_ui::{Fixed, Rect, Snapped, snap};

use crate::frame::{Area, Rect as Cells};

/// The units that make a cell.
pub const CELL: Fixed = Fixed::ONE;

/// How many units `cells` columns or rows are.
#[must_use]
pub fn of(cells: u16) -> Fixed {
    Fixed::from_units(i32::from(cells))
}

/// The rect of units that is the rect of cells `cells`.
#[must_use]
pub fn to_units(cells: Cells) -> Rect {
    Rect::new(
        of(cells.col),
        of(cells.row),
        of(cells.area.cols),
        of(cells.area.rows),
    )
}

/// The cells that `rect` covers once it is put on the grid. What is before the first column or
/// row is cut off, since a frame has none.
#[must_use]
pub fn to_cells(rect: Rect) -> Cells {
    snapped_to_cells(snap(rect, CELL))
}

/// The cells that `snapped` covers, cut as `to_cells` cuts.
#[must_use]
pub fn snapped_to_cells(snapped: Snapped) -> Cells {
    let Snapped {
        left,
        top,
        width,
        height,
    } = snapped;
    // A rect that begins before the grid has only what is on it
    let cut_left = left.min(0).unsigned_abs();
    let cut_top = top.min(0).unsigned_abs();
    let cells = |count: u32| u16::try_from(count).unwrap_or(u16::MAX);
    Cells::new(
        u16::try_from(left.max(0)).unwrap_or(u16::MAX),
        u16::try_from(top.max(0)).unwrap_or(u16::MAX),
        Area::new(
            cells(width.saturating_sub(cut_left)),
            cells(height.saturating_sub(cut_top)),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_and_units_go_back_and_forth() {
        let cells = Cells::new(3, 2, Area::new(10, 4));

        assert_eq!(to_cells(to_units(cells)), cells);
    }

    #[test]
    fn what_is_before_the_grid_is_cut_off() {
        let rect = Rect::new(
            Fixed::from_units(-4),
            Fixed::ZERO,
            Fixed::from_units(10),
            Fixed::ONE,
        );

        assert_eq!(to_cells(rect), Cells::new(0, 0, Area::new(6, 1)));
    }
}
