use std::ops;

use super::{PaintSource, Selection, Slot, SlotPosition, Text, Wrap};
use crate::{
    frame::{Area, Cell, CellPosition, Grapheme, Look, Rect},
    input::Mode,
    layout::{Canvas, Element},
    theme::Tag,
};

impl Element for Text {
    fn is_dirty(&self) -> bool {
        self.is_dirty
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.viewport.rows_of(&self.buffer, Area::new(cols, max))
    }

    /// Writes the text's cells into `canvas`, and puts the cursor where the head is.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let cursor = self.lay_out(rect);
        self.draw(rect, cursor, canvas);
    }
}

/// How `look`, the cell of the head, is drawn under the terminal's cursor. A cursor alone shows
/// the match under it, if there is one, and not the selection that is its own cell.
fn under_cursor(look: Look, is_lone_cursor: bool, match_at_head: Option<Tag>) -> Look {
    if !is_lone_cursor {
        return look;
    }
    let mut under = Look {
        selected: None,
        ..look
    };
    if let Some(tag) = match_at_head {
        under.set(tag);
    }
    under
}

impl Text {
    /// Moves the text to `rect` and scrolls to the cursor, so what is drawn is where the cursor
    /// is. Returns where the cursor goes in the frame, none if the area is empty.
    ///
    /// This is the first half of `render`, apart so that an owner can look at what is in view
    /// (`visible_bytes`) and set the layers of paints for it before `draw` writes it.
    pub(crate) fn lay_out(&mut self, rect: Rect) -> Option<CellPosition> {
        self.resize(rect);
        let cursor = self.cursor_position();
        self.refresh_wrap();
        cursor
    }

    /// The second half of `render`, for the `cursor` that `lay_out` returned for `rect`. It draws
    /// the cells and the cursor, so what an owner lays over the text is drawn after it.
    pub(crate) fn draw(
        &mut self,
        rect: Rect,
        cursor: Option<CellPosition>,
        canvas: &mut Canvas<'_>,
    ) {
        let selected = self.selection_range();
        // A cursor alone is left to the terminal to draw, a selection goes on under it
        let head_byte = self.selection.head();
        let is_lone_cursor = self.selection.anchor() == head_byte;
        let match_at_head = if is_lone_cursor {
            self.paints.tag_at(PaintSource::Matches, head_byte)
        } else {
            None
        };
        let current_line = if self.limits.is_frozen() {
            self.marked_line
        } else {
            Some(self.buffer.rope().line_of_byte(self.selection.head()))
        };
        // The line of the row being drawn is looked up once for the cells of the row
        let mut row_on_line = (usize::MAX, None);
        // The tails of a glyph are underlined as it is
        let mut problem = None;
        let mut words = self.paints.sweep(PaintSource::Words);
        let mut tints = self.paints.sweep(PaintSource::Tint);
        let mut matches = self.paints.sweep(PaintSource::Matches);
        let mut problems = self.paints.sweep(PaintSource::Problems);
        // How the head looks under the terminal's cursor, and how many cells it is
        let mut head: Option<(Look, u16)> = None;
        for (pos, slot) in self.viewport.wrap().slots() {
            if row_on_line.0 != pos.row {
                let on_line = self
                    .viewport
                    .wrap()
                    .row_metadata(pos.row)
                    .is_some_and(|metadata| Some(metadata.line) == current_line);
                row_on_line = (pos.row, on_line.then_some(Tag::CurrentLine));
            }
            let mut cell = Self::cell(
                self.viewport.wrap(),
                self.selection,
                self.mode,
                slot,
                pos,
                &selected,
            );
            cell.look.line = row_on_line.1;
            match slot {
                Slot::Glyph(glyph) => problem = problems.tag_at(glyph.start()),
                Slot::Tail(_) => {}
                Slot::Marker(_) | Slot::Blank => problem = None,
            }
            // The layer is of the diagnostic tier, which its invariants say
            cell.look.diagnostic = problem;
            // The selection of the text goes over a match, and a match shows on the tails of a
            // glyph as it does on the glyph
            if let Slot::Glyph(_) | Slot::Tail(_) = slot
                && cell.look.selected.is_none()
                && let Some(glyph) = self.viewport.wrap().glyph(slot)
                && let Some(tag) = matches.tag_at(glyph.start())
            {
                // The layer is of the selected tier, which its invariants say
                cell.look.selected = Some(tag);
            }
            // Tails are blanks, only the glyph itself has a color, and a tint is over the words
            if let Slot::Glyph(glyph) = slot
                && let Some(tag) = tints
                    .tag_at(glyph.start())
                    .or_else(|| words.tag_at(glyph.start()))
            {
                // The layers are of the content tier, which their invariants say. `Look::set`
                // would pick the field by the tag, but it slows this loop by half
                cell.look.content = tag;
            }
            if self.limits.is_frozen() {
                cell.look = Look {
                    content: cell.look.content,
                    line: row_on_line.1,
                    ..Look::default()
                };
            }
            if cell.look.cursor.is_some() {
                let under = under_cursor(cell.look, is_lone_cursor, match_at_head);
                // The tails of a glyph come after it, and are under the cursor with it
                let (look, cols) = head.unwrap_or((under, 0));
                head = Some((look, cols + 1));
            }
            canvas.write(Self::cell_position(rect, pos), cell);
        }
        if let Some(cursor) = cursor.filter(|_| !self.limits.is_frozen()) {
            match head {
                Some((look, cols)) => canvas.set_cursor_over(cursor, look, cols),
                None => canvas.set_cursor(cursor),
            }
        }

        self.mark_drawn();
    }

    /// The bytes of the text the wrap shows, from the first row's start to the last row's end.
    pub(crate) fn visible_bytes(&self) -> ops::Range<usize> {
        let mut rows = self.viewport.wrap().rows();
        let Some(first) = rows.next() else {
            return 0..0;
        };
        let last = rows.last().unwrap_or(first);
        first.metadata.from_byte..last.metadata.to_byte
    }

    /// The cell the slot at `pos` renders as. `selected` is the selection's byte range.
    ///
    /// Takes the parts of the text it reads instead of the text, so `draw` can keep the buffer
    /// borrowed meanwhile.
    fn cell(
        wrap: &Wrap,
        selection: Selection,
        mode: Mode,
        slot: Slot,
        pos: SlotPosition,
        selected: &ops::Range<usize>,
    ) -> Cell {
        let blank = Cell {
            grapheme: Grapheme::blank(),
            ..Cell::default()
        };
        let Some(glyph) = wrap.glyph(slot) else {
            return match slot {
                Slot::Marker(c) => Cell {
                    grapheme: Grapheme::from_char(c),
                    look: Look {
                        content: Tag::Marker,
                        ..Look::default()
                    },
                    ..blank
                },
                Slot::Blank | Slot::Glyph(_) | Slot::Tail(_) => blank,
            };
        };

        // A tail is covered when the head prints wide enough to reach it, the rest (a tab,
        // a too long grapheme shown as U+FFFD) print as blanks
        let (grapheme, covered) = match slot {
            Slot::Tail(head_index) => {
                let offset = wrap.slot_index(pos) - head_index;
                (Grapheme::blank(), offset < glyph.grapheme().width())
            }
            Slot::Glyph(_) | Slot::Marker(_) | Slot::Blank => (glyph.grapheme(), false),
        };

        Cell {
            grapheme,
            // The content is set by `draw`, which walks the cells in order
            look: Look {
                content: Tag::Plain,
                line: None,
                diagnostic: None,
                selected: selected
                    .contains(&glyph.start())
                    .then_some(mode.selection_tag()),
                cursor: glyph
                    .to_range()
                    .contains(&selection.head())
                    .then_some(mode.cursor_tag()),
            },
            covered,
        }
    }
}
