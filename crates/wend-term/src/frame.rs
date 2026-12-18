use crate::style::Style;

mod area;
pub use area::{Area, Rect};
mod grapheme;
pub use grapheme::Grapheme;
mod layer;
pub use layer::Layer;

/// Holds what to draw in one terminal cell.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cell {
    pub grapheme: Grapheme,
    pub style: Style,
    /// Stamped by the `Canvas` the cell is drawn through, so an element never picks it.
    pub layer: Layer,
    /// Drawn by the wide grapheme to its left, so there is nothing to print. Printing
    /// into half of a wide grapheme makes the terminal blank all of it.
    pub covered: bool,
}

/// Locates a cell in the frame, which covers the whole terminal, not just one view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CellPosition {
    pub col: u16,
    pub row: u16,
}

impl CellPosition {
    #[must_use]
    pub fn new(col: u16, row: u16) -> Self {
        Self { col, row }
    }
}

/// Holds what the editor shows, one cell per terminal cell.
///
/// The cells are stored row by row and there are always exactly `area.len()` of them,
/// which every lookup by position relies on.
#[derive(Debug, Clone)]
pub struct Frame {
    area: Area,
    cells: Vec<Cell>,
    cursor: Option<CellPosition>,
    /// The layer the cursor was put on, so a cursor on a higher layer is kept.
    cursor_layer: Layer,
    /// Whether the terminal's own cursor shows where the cursor is.
    is_cursor_shown: bool,
    /// The style the cells under the cursor get if it is still theirs when the frame is finished,
    /// and how many cells that is.
    under_cursor: Option<(Style, u16)>,
}

impl Frame {
    /// Whether `other` puts the same on screen, whatever layers drew it.
    #[cfg(debug_assertions)]
    #[must_use]
    pub fn looks_like(&self, other: &Self) -> bool {
        let drawn = |cell: &Cell| (cell.grapheme, cell.style, cell.covered);
        self.area == other.area
            && self.cursor() == other.cursor()
            && self.shown_cursor() == other.shown_cursor()
            && self
                .cells
                .iter()
                .map(drawn)
                .eq(other.cells.iter().map(drawn))
    }

    /// Creates a frame of blank cells.
    #[must_use]
    pub fn new(area: Area, cursor: Option<CellPosition>) -> Self {
        Self {
            area,
            cells: vec![Cell::default(); area.len()],
            cursor,
            cursor_layer: Layer::BOTTOM,
            is_cursor_shown: false,
            under_cursor: None,
        }
    }

    /// Puts the cursor as [`Frame::put_cursor`] does, over `cols` cells that are drawn as `style`
    /// if the terminal's cursor is still there when the frame is finished, with
    /// [`Frame::finish_cursor`].
    pub fn put_cursor_over(&mut self, pos: CellPosition, layer: Layer, style: Style, cols: u16) {
        if self.takes_cursor(layer) {
            self.put_cursor(pos, layer);
            self.under_cursor = Some((style, cols));
        }
        self.check_invariants();
    }

    fn takes_cursor(&self, layer: Layer) -> bool {
        self.cursor.is_none() || layer >= self.cursor_layer
    }

    /// Whether `finish_cursor` has nothing left to do.
    pub(crate) fn is_cursor_finished(&self) -> bool {
        self.under_cursor.is_none()
    }

    /// Gives the cells under the shown cursor the style they were said to have there. For when
    /// everything is drawn, since until then a later draw can take the cursor.
    pub fn finish_cursor(&mut self) {
        let under = self.under_cursor.take();
        let (Some(at), Some((style, cols))) = (self.shown_cursor(), under) else {
            return;
        };
        let end = at.col.saturating_add(cols).min(self.area.cols);
        for col in at.col..end {
            let index = self.index(CellPosition::new(col, at.row));
            let cell = &mut self.cells[index];
            if cell.layer <= self.cursor_layer {
                cell.style = style;
            }
        }
        self.check_invariants();
    }

    /// Says whether the terminal's own cursor shows where this frame's cursor is. It doesn't
    /// until it is told to, for a consumer that draws the cursor as a cell.
    pub fn set_cursor_shown(&mut self, is_shown: bool) {
        self.is_cursor_shown = is_shown;
    }

    /// Where the terminal's own cursor shows, none when it is hidden: the frame has no cursor,
    /// or doesn't show it.
    #[must_use]
    pub fn shown_cursor(&self) -> Option<CellPosition> {
        self.cursor.filter(|_| self.is_cursor_shown)
    }

    /// Returns where the cursor is, none when the area is empty and can't show it.
    #[must_use]
    pub fn cursor(&self) -> Option<CellPosition> {
        self.cursor
    }

    /// Puts the cursor at `pos` unless it is already on a higher layer than `layer`. A write on
    /// a higher layer than the cursor's takes the cursor away if it lands on its cell.
    pub fn put_cursor(&mut self, pos: CellPosition, layer: Layer) {
        if self.takes_cursor(layer) {
            self.cursor = Some(pos);
            self.cursor_layer = layer;
            self.under_cursor = None;
        }
        self.check_invariants();
    }

    /// Checks the rules every function has to leave the frame in. Debug builds only.
    ///
    /// # Panics
    ///
    /// In debug builds, if a rule is broken.
    pub fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        assert_eq!(
            self.cells.len(),
            self.area.len(),
            "new and resize size the cells to the area, and nothing else changes their number"
        );
    }

    /// Takes the cursor away and leaves the cells, for a frame that is drawn from but has no
    /// one at the keys any more.
    pub fn forget_cursor(&mut self) {
        self.cursor = None;
        self.cursor_layer = Layer::BOTTOM;
        self.under_cursor = None;
    }

    /// Blanks every cell and takes the cursor away, so a frame that is drawn again starts with
    /// nothing from the last draw, on any layer.
    pub fn clear(&mut self) {
        self.cells.fill(Cell::default());
        self.cursor = None;
        self.cursor_layer = Layer::BOTTOM;
        self.is_cursor_shown = false;
        self.under_cursor = None;
        self.check_invariants();
    }

    pub fn iter(&self) -> impl Iterator<Item = (CellPosition, &Cell)> {
        let Area { cols, rows } = self.area;
        (0..rows)
            .flat_map(move |row| (0..cols).map(move |col| CellPosition::new(col, row)))
            .zip(self.cells.iter())
    }

    /// Fits the frame to `area`, blanks every cell and takes the cursor away, since at a new size
    /// the old cells would land on other positions and the cursor could be outside.
    pub fn resize(&mut self, area: Area) {
        self.area = area;
        self.cursor = None;
        self.cursor_layer = Layer::BOTTOM;
        self.under_cursor = None;
        self.cells.clear();
        self.cells.resize(area.len(), Cell::default());
        self.check_invariants();
    }

    #[must_use]
    pub fn area(&self) -> Area {
        self.area
    }

    fn index(&self, pos: CellPosition) -> usize {
        assert!(
            pos.col < self.area.cols && pos.row < self.area.rows,
            "cell position must lie within the frame area ({pos:?} vs {:?})",
            self.area
        );
        usize::from(pos.col) + usize::from(pos.row) * self.area.width()
    }

    /// # Panics
    ///
    /// If `pos` is outside the frame's area.
    #[must_use]
    pub fn get(&self, pos: CellPosition) -> &Cell {
        &self.cells[self.index(pos)]
    }

    /// Writes `cell` unless the cell at `pos` is on a higher layer than it. A write on a
    /// higher layer than the cursor's also takes the cursor away when it lands on its cell.
    ///
    /// Replacing half of a wide grapheme blanks the other half, because a terminal that is
    /// told to print into half of one blanks all of it.
    ///
    /// # Panics
    ///
    /// If `pos` is outside the frame's area.
    pub fn write(&mut self, pos: CellPosition, cell: Cell) {
        let index = self.index(pos);
        let replaced = self.cells[index];
        if replaced.layer > cell.layer {
            return;
        }
        // A cursor under a cell of a higher layer would show through it
        if self.cursor == Some(pos) && cell.layer > self.cursor_layer {
            self.cursor = None;
        }
        // The cell to the right is covered only while the one at `index` is the wide head
        if usize::from(pos.col) + 1 < self.area.width() && self.cells[index + 1].covered {
            self.cells[index + 1].covered = false;
        }
        // The head of a wide grapheme is left without its other half, unless this cell is
        // the other half of a wide grapheme written in turn
        if replaced.covered && !cell.covered && pos.col > 0 {
            self.cells[index - 1] = Cell {
                grapheme: Grapheme::blank(),
                layer: replaced.layer,
                ..Cell::default()
            };
        }
        self.cells[index] = cell;
        self.check_invariants();
    }

    /// Draws what `other` has above the bottom layer onto this frame, `down` rows lower than it
    /// is there, which is a window that is drawn apart and put on the screen where it is now. What
    /// falls under the last row is cut. The cursor of `other` goes with it, and takes this one's
    /// away when it is cut, if it is on as high a layer.
    pub fn lay_over(&mut self, other: &Self, down: u16) {
        let (cols, rows) = (self.area.cols, self.area.rows);
        let lower = |at: CellPosition| {
            let row = at.row.checked_add(down).filter(|&row| row < rows);
            row.filter(|_| at.col < cols)
                .map(|row| CellPosition::new(at.col, row))
        };
        for (at, cell) in other.iter() {
            if cell.layer == Layer::BOTTOM {
                continue;
            }
            if let Some(to) = lower(at) {
                self.write(to, *cell);
            }
        }
        let Some(at) = other.cursor else {
            return;
        };
        let layer = other.cursor_layer;
        match (lower(at), other.under_cursor) {
            (Some(to), Some((style, width))) => self.put_cursor_over(to, layer, style, width),
            (Some(to), None) => self.put_cursor(to, layer),
            (None, _) if self.takes_cursor(layer) => {
                self.cursor = None;
                self.cursor_layer = layer;
                self.under_cursor = None;
            }
            (None, _) => {}
        }
        self.check_invariants();
    }

    /// The cells of row `row`, for the screen to bring up to date with another frame.
    pub(crate) fn row_mut(&mut self, row: u16) -> &mut [Cell] {
        let start = self.index(CellPosition::new(0, row));
        let width = self.area.width();
        &mut self.cells[start..start + width]
    }

    /// Makes this frame show what `other` shows, with every cell on the bottom layer, so whatever
    /// is drawn onto it next is over what is there.
    pub(crate) fn copy_from(&mut self, other: &Self) {
        self.area = other.area;
        self.cells.clear();
        self.cells.extend(other.cells.iter().map(|cell| Cell {
            layer: Layer::BOTTOM,
            ..*cell
        }));
        self.copy_cursor_from(other);
    }

    /// Takes the cursor of `other`, on the bottom layer.
    pub(crate) fn copy_cursor_from(&mut self, other: &Self) {
        self.cursor = other.cursor;
        self.cursor_layer = Layer::BOTTOM;
        self.is_cursor_shown = other.is_cursor_shown;
        self.under_cursor = None;
        self.check_invariants();
    }

    /// # Panics
    ///
    /// If `row` is outside the frame's area.
    #[must_use]
    pub fn row(&self, row: u16) -> &[Cell] {
        let start = self.index(CellPosition::new(0, row));
        &self.cells[start..start + self.area.width()]
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Color;

    #[test]
    fn a_resize_takes_the_cursor_away() {
        let mut frame = Frame::new(Area::new(4, 1), None);
        frame.set_cursor_shown(true);
        frame.put_cursor_over(CellPosition::new(3, 0), Layer::BOTTOM, Style::NONE, 1);

        frame.resize(Area::new(2, 1));
        frame.finish_cursor();

        assert_eq!(frame.cursor(), None, "it would be outside the frame");
    }

    #[test]
    fn a_cell_stays_within_its_size() {
        // The frame holds one per terminal cell, so a field added to the style is paid for
        // on every cell of every frame
        assert_eq!(
            size_of::<Style>(),
            14,
            "three colors, the modifiers and the line"
        );
        assert_eq!(
            size_of::<Cell>(),
            48,
            "32 for the grapheme, 14 for the style, and the layer and covered"
        );
    }

    /// A style that tells a cell from a blank one.
    fn marked() -> Style {
        Style {
            foreground: Some(Color::rgb(1, 2, 3)),
            ..Style::default()
        }
    }

    fn cell(c: char, layer: Layer) -> Cell {
        Cell {
            grapheme: Grapheme::from_char(c),
            layer,
            ..Cell::default()
        }
    }

    fn wide_head(c: char) -> Cell {
        cell(c, Layer::BOTTOM)
    }

    fn tail() -> Cell {
        Cell {
            grapheme: Grapheme::blank(),
            covered: true,
            ..Cell::default()
        }
    }

    /// A frame of one row of `text` on `layer`, with the cursor on its first cell.
    fn window(text: &str, rows: u16, layer: Layer) -> Frame {
        let mut frame = Frame::new(Area::new(4, rows), None);
        for (col, letter) in (0..).zip(text.chars()) {
            frame.write(CellPosition::new(col, 0), cell(letter, layer));
        }
        frame.put_cursor(CellPosition::new(0, 0), layer);
        frame
    }

    fn row_text(frame: &Frame, row: u16) -> String {
        frame
            .row(row)
            .iter()
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect()
    }

    #[test]
    fn a_frame_laid_over_another_lower_moves_what_is_above_the_bottom_layer() {
        let mut under = Frame::new(Area::new(4, 3), None);
        under.write(CellPosition::new(3, 1), cell('z', Layer::BOTTOM));
        let mut over = window("ab", 3, Layer::BOTTOM.lift(1));
        over.write(CellPosition::new(2, 0), cell('x', Layer::BOTTOM));

        under.lay_over(&over, 1);

        assert_eq!(row_text(&under, 0), "    ", "nothing is left where it was");
        assert_eq!(row_text(&under, 1), "ab z", "the bottom layer isn't taken");
        assert_eq!(
            under.cursor(),
            Some(CellPosition::new(0, 1)),
            "it goes along"
        );
    }

    #[test]
    fn what_falls_under_the_last_row_is_cut_and_takes_the_cursor_with_it() {
        let mut under = Frame::new(Area::new(4, 2), Some(CellPosition::new(3, 1)));
        under.put_cursor(CellPosition::new(3, 1), Layer::BOTTOM);
        let over = window("ab", 2, Layer::BOTTOM.lift(1));

        under.lay_over(&over, 2);

        assert_eq!(row_text(&under, 0), "    ");
        assert_eq!(row_text(&under, 1), "    ");
        assert_eq!(under.cursor(), None, "the cursor under the window is gone");
    }

    #[test]
    fn a_frame_laid_over_at_zero_is_the_same_as_drawing_on_it() {
        let over = window("ab", 1, Layer::BOTTOM.lift(1));
        let mut direct = Frame::new(Area::new(4, 1), None);
        direct.write(CellPosition::new(0, 0), cell('a', Layer::BOTTOM.lift(1)));
        direct.write(CellPosition::new(1, 0), cell('b', Layer::BOTTOM.lift(1)));
        direct.put_cursor(CellPosition::new(0, 0), Layer::BOTTOM.lift(1));
        let mut laid = Frame::new(Area::new(4, 1), None);

        laid.lay_over(&over, 0);

        assert!(laid.looks_like(&direct));
    }

    #[test]
    fn a_cursor_forgotten_is_not_laid_over() {
        let mut over = window("ab", 1, Layer::BOTTOM.lift(1));
        over.forget_cursor();
        let mut under = Frame::new(Area::new(4, 1), None);

        under.lay_over(&over, 0);

        assert_eq!(under.cursor(), None);
        assert_eq!(row_text(&under, 0), "ab  ", "the cells stay");
    }

    #[test]
    fn a_cell_does_not_replace_one_on_a_higher_layer() {
        let mut frame = Frame::new(Area::new(1, 1), None);
        let pos = CellPosition::new(0, 0);

        frame.write(pos, cell('a', Layer::BOTTOM.lift(1)));
        frame.write(pos, cell('b', Layer::BOTTOM));
        assert_eq!(
            frame.get(pos).grapheme.as_str_sanitize(),
            "a",
            "the lower loses"
        );

        frame.write(pos, cell('c', Layer::BOTTOM.lift(1)));
        assert_eq!(
            frame.get(pos).grapheme.as_str_sanitize(),
            "c",
            "the same layer wins"
        );

        frame.write(pos, cell('d', Layer::BOTTOM.lift(2)));
        assert_eq!(
            frame.get(pos).grapheme.as_str_sanitize(),
            "d",
            "the higher wins"
        );
    }

    #[test]
    fn replacing_the_head_of_a_wide_grapheme_uncovers_its_other_half() {
        let mut frame = Frame::new(Area::new(3, 1), None);
        frame.write(CellPosition::new(0, 0), wide_head('漢'));
        frame.write(CellPosition::new(1, 0), tail());

        frame.write(CellPosition::new(0, 0), cell('a', Layer::BOTTOM.lift(1)));

        assert!(
            !frame.get(CellPosition::new(1, 0)).covered,
            "nothing is left to cover, so the terminal prints a blank there"
        );
    }

    #[test]
    fn replacing_the_other_half_of_a_wide_grapheme_blanks_its_head() {
        let mut frame = Frame::new(Area::new(3, 1), None);
        frame.write(CellPosition::new(0, 0), wide_head('漢'));
        frame.write(CellPosition::new(1, 0), tail());

        frame.write(CellPosition::new(1, 0), cell('a', Layer::BOTTOM.lift(1)));

        assert_eq!(
            frame
                .get(CellPosition::new(0, 0))
                .grapheme
                .as_str_sanitize(),
            " ",
            "half a wide grapheme is not printed"
        );
        assert_eq!(
            frame
                .get(CellPosition::new(1, 0))
                .grapheme
                .as_str_sanitize(),
            "a"
        );
    }

    #[test]
    fn writing_a_wide_grapheme_in_order_keeps_both_halves() {
        let mut frame = Frame::new(Area::new(3, 1), None);

        frame.write(CellPosition::new(0, 0), wide_head('漢'));
        frame.write(CellPosition::new(1, 0), tail());

        assert_eq!(
            frame
                .get(CellPosition::new(0, 0))
                .grapheme
                .as_str_sanitize(),
            "漢"
        );
        assert!(frame.get(CellPosition::new(1, 0)).covered, "its other half");
    }

    #[test]
    fn clearing_takes_back_the_cells_and_the_cursor() {
        let mut frame = Frame::new(Area::new(2, 1), None);
        frame.write(CellPosition::new(0, 0), cell('a', Layer::BOTTOM.lift(3)));
        frame.put_cursor(CellPosition::new(1, 0), Layer::BOTTOM.lift(3));

        frame.clear();
        frame.put_cursor(CellPosition::new(0, 0), Layer::BOTTOM);
        frame.write(CellPosition::new(0, 0), cell('b', Layer::BOTTOM));

        assert_eq!(
            frame
                .get(CellPosition::new(0, 0))
                .grapheme
                .as_str_sanitize(),
            "b"
        );
        assert_eq!(
            frame.cursor(),
            Some(CellPosition::new(0, 0)),
            "the layers from before don't block the new draw"
        );
    }

    #[test]
    fn resize_blanks_every_cell() {
        let mut frame = Frame::new(Area::new(4, 2), None);
        frame.write(
            CellPosition::new(3, 0),
            Cell {
                style: marked(),
                ..Cell::default()
            },
        );
        frame.resize(Area::new(2, 4));

        assert_eq!(frame.area(), Area::new(2, 4));
        assert!(
            frame.iter().all(|(_, cell)| cell.style == Style::default()),
            "nothing from the old width shows up at another position"
        );
    }

    #[test]
    #[should_panic(expected = "within the frame area")]
    fn get_panics_when_col_is_past_width() {
        let frame = Frame::new(Area::new(4, 2), None);
        let _ = frame.get(CellPosition::new(4, 0));
    }

    #[test]
    #[should_panic(expected = "within the frame area")]
    fn write_panics_when_col_is_past_width() {
        let mut frame = Frame::new(Area::new(4, 2), None);
        frame.write(CellPosition::new(4, 0), cell('x', Layer::BOTTOM));
    }
}
