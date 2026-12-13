use super::{Glyph, RowMetadata, ScrollOffset, Slot, SlotPosition, Wrap};
use crate::{
    buffer::Buffer,
    frame::{Area, Grapheme},
};

impl Wrap {
    pub(super) fn resize(&mut self, area: Area, scroll_offset: ScrollOffset) {
        self.area = area;
        // Counted back up by the rows the rebuild actually skips
        self.scroll_offset = ScrollOffset::new(scroll_offset.line, 0);

        self.row_metadata.clear();
        self.row_metadata.resize_with(self.area.height(), || None);
        self.slots.clear();
        self.slots.resize_with(area.len(), || Slot::Blank);
    }

    /// Lays `buffer` out from `scroll_offset`. The row is clamped to the rows the first line
    /// has, `scroll_offset()` returns where the wrap really starts.
    pub(in crate::text_box) fn rebuild(
        &mut self,
        buffer: &Buffer,
        area: Area,
        scroll_offset: ScrollOffset,
    ) {
        self.resize(area, scroll_offset);
        // Nothing fits, and a row with no columns would never fill up
        if area.is_empty() {
            return;
        }

        Builder::new(self, scroll_offset, None).lay_out(buffer);
        self.check_invariants();
    }

    /// Lays `line` out `cols` wide on a one-row scratch grid until the row holding `byte`, and
    /// returns that row's index within `line`.
    pub(super) fn rebuild_to_byte(
        &mut self,
        buffer: &Buffer,
        cols: u16,
        line: usize,
        byte: usize,
    ) -> usize {
        let area = Area::new(cols, 1);
        let scroll_offset = ScrollOffset::new(line, usize::MAX);
        self.resize(area, scroll_offset);
        if area.is_empty() {
            return 0;
        }

        Builder::new(self, scroll_offset, Some(byte)).lay_out(buffer);
        self.check_invariants();
        self.scroll_offset().row
    }
}

/// Fills the grid of a `Wrap` with text, one grapheme at a time.
///
/// `row_cursor` and `col_cursor` are the next slot to write, and `byte_cursor` is the byte of
/// the text it will hold.
struct Builder<'a> {
    wrap: &'a mut Wrap,
    /// Counts the rows of the first line still to skip.
    skip_rows: usize,
    /// When set, stops skipping on the row that holds this byte so `scroll_offset().row` names it.
    stop_at_byte: Option<usize>,
    row_cursor: usize,
    col_cursor: usize,
    line_cursor: usize,
    row_start_byte: usize,
    byte_cursor: usize,
}

impl<'a> Builder<'a> {
    fn new(wrap: &'a mut Wrap, scroll_offset: ScrollOffset, stop_at_byte: Option<usize>) -> Self {
        Self {
            wrap,
            skip_rows: scroll_offset.row,
            stop_at_byte,
            row_cursor: 0,
            col_cursor: 0,
            line_cursor: scroll_offset.line,
            row_start_byte: 0,
            byte_cursor: 0,
        }
    }

    fn lay_out(mut self, buffer: &Buffer) {
        let start = buffer.rope().byte_of_line(self.line_cursor);
        self.byte_cursor = start;
        self.row_start_byte = start;

        let mut reached_end = true;
        for grapheme in buffer.rope().byte_slice(start..).graphemes() {
            if self.row_cursor >= self.wrap.area.height() {
                reached_end = false;
                break;
            }

            self.write_grapheme(&grapheme);
        }

        // A virtual glyph one past the last byte, so the cursor always has somewhere to be,
        // even in an empty buffer, and text can be appended at the end
        if reached_end {
            let end = buffer.rope().byte_len();
            self.write(Slot::Glyph(Glyph::new(end, end + 1, 0, Grapheme::blank())));
        }

        // The buffer ended before we skipped as many rows as asked, show its last row
        self.skip_rows = 0;
        if self.col_cursor > 0 {
            self.seal();
        }
    }

    fn new_line(&mut self) {
        // The line ended before we skipped as many rows as asked, show its last row
        self.skip_rows = 0;
        self.seal();
        self.line_cursor += 1;
    }

    /// Seals the current row, appends row metadata.
    fn seal(&mut self) {
        // Past the last row, there is nothing left to seal
        if self.row_cursor >= self.wrap.area.height() {
            return;
        }

        // Stop skipping once the current row holds the target byte
        if self
            .stop_at_byte
            .is_some_and(|byte| byte < self.byte_cursor)
        {
            self.skip_rows = 0;
        }

        // A skipped row is laid out like any other so it wraps the same, the next row
        // writes over its slots
        if self.skip_rows > 0 {
            self.skip_rows -= 1;
            let ScrollOffset { line, row } = self.wrap.scroll_offset;
            self.wrap.scroll_offset = ScrollOffset::new(line, row + 1);
            self.row_start_byte = self.byte_cursor;
            self.col_cursor = 0;
            return;
        }

        self.wrap.row_metadata[self.row_cursor] = Some(RowMetadata {
            line: self.line_cursor,
            from_byte: self.row_start_byte,
            to_byte: self.byte_cursor,
            len: self.col_cursor,
        });

        let from = self
            .wrap
            .slot_index(SlotPosition::new(self.col_cursor, self.row_cursor));
        let to = self
            .wrap
            .slot_index(SlotPosition::new(0, self.row_cursor + 1));
        self.wrap
            .slots
            .get_mut(from..to)
            .expect("the row cursor is below the area's height, so its row is inside the grid")
            .fill(Slot::Blank);

        self.row_start_byte = self.byte_cursor;

        self.col_cursor = 0;
        self.row_cursor += 1;
    }

    fn write_grapheme(&mut self, grapheme: &str) {
        let width = self.wrap.area.width();
        let is_tab = grapheme == "\t";
        // Compute what will actually be drawn first: a grapheme too long to store inline
        // prints as U+FFFD (width 1) and must not claim tails for its original width
        let shown = Grapheme::from_bytes_iter(grapheme.bytes());
        // A wide glyph that doesn't fit the rest of the row moves to the next one, the
        // terminal can't draw half of it. Unless it wouldn't fit there either.
        let wide_tails = shown.width().saturating_sub(1);
        if !is_tab {
            let cols = wide_tails + 1;
            let fits_row = self.col_cursor + cols <= width;
            let fits_wrapped = self.wrap_col() + cols <= width;
            if !fits_row && fits_wrapped && self.col_cursor < width {
                self.wrap();
            }
        }

        // A glyph never spills onto the next row: a row that starts there, such as the top
        // of a scrolled text box, would hold tails without their glyph
        let start_col = if self.col_cursor >= width {
            self.wrap_col()
        } else {
            self.col_cursor
        };
        let room = (width - start_col).max(1);
        let glyph = if is_tab {
            // Up to the next tab stop, a whole tab width when already on one; capped to what
            // a glyph's u8 tail count can hold
            let tab_width = self.wrap.tab_width;
            let tails = tab_width - start_col % tab_width - 1;
            let max_tails = (room - 1).min(usize::from(u8::MAX));
            self.glyph_at_cursor(grapheme, tails.min(max_tails), shown)
        } else if wide_tails < room {
            self.glyph_at_cursor(grapheme, wide_tails, shown)
        } else {
            // Nowhere to put its tails, so it is shown as U+FFFD, the way a grapheme too
            // long for a glyph is
            self.glyph_at_cursor(grapheme, 0, Grapheme::from_char('\u{FFFD}'))
        };
        self.write(Slot::Glyph(glyph));
        if grapheme.ends_with('\n') {
            self.new_line();
        }
    }

    /// A glyph for the bytes of `grapheme` that prints as `shown`.
    fn glyph_at_cursor(&self, grapheme: &str, tails: usize, shown: Grapheme) -> Glyph {
        Glyph::new(
            self.byte_cursor,
            self.byte_cursor + grapheme.len(),
            tails,
            shown,
        )
    }

    /// Writes a single slot, handles auto sealing and overflow protection.
    fn write(&mut self, slot: Slot) {
        // Wrap lazily, only once something actually needs the next row. Wrapping right
        // after filling a row would give a newline in the last column an empty ↩ row.
        if self.col_cursor >= self.wrap.area.width() {
            self.wrap();
        }

        if self.row_cursor >= self.wrap.area.height() {
            return;
        }

        let index = self
            .wrap
            .slot_index(SlotPosition::new(self.col_cursor, self.row_cursor));
        *self.wrap.slots.get_mut(index).expect(
            "both cursors are inside the area after the wrap and height checks, so the slot is \
             inside the grid",
        ) = slot;

        self.col_cursor += 1;

        if let Slot::Glyph(glyph) = slot {
            self.byte_cursor = glyph.end();
            for _ in 0..glyph.tails() {
                self.write(Slot::Tail(index));
            }
        }
    }

    /// Seals the row and starts a wrapped one, its text begins at `wrap_col`.
    fn wrap(&mut self) {
        self.seal();
        if self.wrap_col() > 0 {
            self.write(Slot::Marker('↩'));
            self.write(Slot::Blank);
        }
    }

    /// Returns the first col of a wrapped row free for text, after the markers.
    fn wrap_col(&self) -> usize {
        // The markers need room or they would wrap forever
        if self.wrap.area.width() > 2 { 2 } else { 0 }
    }
}
