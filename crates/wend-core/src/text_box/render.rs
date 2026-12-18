use std::{mem, ops};

use super::{Selection, Slot, SlotPosition, Spans, TextBox, Wrap};
use crate::{
    frame::{Area, Cell, Content, Grapheme, Look, Rect, Selected},
    input::Mode,
    layout::{Canvas, Element, Layout},
};

impl Element for TextBox {
    fn is_dirty(&self) -> bool {
        self.is_dirty
    }

    /// Takes all the room it is given.
    fn layout(&self) -> Layout {
        Layout::FILL
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.viewport.rows_of(&self.buffer, Area::new(cols, max))
    }

    /// Writes the text box's cells into `canvas`, and puts the cursor where the head is.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.resize(rect);
        // Scrolls to the cursor first, so what is drawn is where the cursor is
        let cursor = self.cursor_position();
        self.refresh_wrap();
        self.find_visible_matches(self.visible_bytes());
        let selected = self.selection_range();
        // A cursor alone is left to the terminal to draw, a selection goes on under it
        let head_byte = self.selection.head();
        let lone_cursor = (self.selection.anchor() == head_byte).then(|| {
            self.searching
                .is_match(head_byte)
                .then_some(Selected::Match)
        });
        let current_line = if self.limits.is_frozen() {
            self.marked_line
        } else {
            Some(self.buffer.rope().line_of_byte(self.selection.head()))
        };
        // The line of the row being drawn is looked up once for the cells of the row
        let mut row_on_line = (usize::MAX, false);
        let mut open = mem::take(&mut self.open_highlights);
        // The highlights borrow the buffer for as long as the loop runs, so the loop only
        // reads the other fields, and doesn't call methods that take the whole text box
        let spans = self.buffer.highlights(self.visible_bytes());
        let mut highlights = Spans::new(spans, &mut open);
        let mut marks = Spans::new(self.marks.iter().cloned(), &mut self.open_marks);
        // The tails of a glyph are marked as it is
        let mut mark = None;
        let mut tint = 0;
        // How the head looks under the terminal's cursor, and how many cells it is
        let mut head: Option<(Look, u16)> = None;
        for (pos, slot) in self.viewport.wrap().slots() {
            if row_on_line.0 != pos.row {
                let on_line = self
                    .viewport
                    .wrap()
                    .row_metadata(pos.row)
                    .is_some_and(|metadata| Some(metadata.line) == current_line);
                row_on_line = (pos.row, on_line);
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
                Slot::Glyph(glyph) => mark = marks.first_in_order_at(glyph.start()),
                Slot::Tail(_) => {}
                Slot::Marker(_) | Slot::Blank => mark = None,
            }
            cell.look.diagnostic = mark;
            if let Slot::Glyph(_) | Slot::Tail(_) = slot
                && cell.look.selected.is_none()
                && let Some(glyph) = self.viewport.wrap().glyph(slot)
                && self.searching.is_match(glyph.start())
            {
                cell.look.selected = Some(Selected::Match);
            }
            if self.limits.is_frozen() {
                cell.look = Look {
                    content: cell.look.content,
                    line: row_on_line.1,
                    ..Look::default()
                };
            }
            // Tails are blanks, only the glyph itself has a color
            if let Slot::Glyph(glyph) = slot
                && let Some(highlight) = highlights.at(glyph.start())
            {
                cell.look.content = Content::Text(highlight);
            }
            if let Slot::Glyph(glyph) = slot
                && let Some(content) = tint_at(&self.tints, &mut tint, glyph.start())
            {
                cell.look.content = content;
            }
            if cell.look.cursor.is_some() {
                let under = Look {
                    selected: lone_cursor.unwrap_or(cell.look.selected),
                    ..cell.look
                };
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

        drop(highlights);
        self.open_highlights = open;
        let at = cursor.filter(|_| !self.limits.is_frozen());
        self.render_annotations(at, canvas);
        self.render_find(canvas);
        self.mark_drawn();
    }
}

impl TextBox {
    /// The bytes of the text the wrap shows, from the first row's start to the last row's end.
    fn visible_bytes(&self) -> ops::Range<usize> {
        let mut rows = self.viewport.wrap().rows();
        let Some(first) = rows.next() else {
            return 0..0;
        };
        let last = rows.last().unwrap_or(first);
        first.metadata.from_byte..last.metadata.to_byte
    }

    /// The cell the slot at `pos` renders as. `selected` is the selection's byte range.
    ///
    /// Takes the parts of the text box it reads instead of the text box, so `render` can keep the
    /// buffer borrowed meanwhile.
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
                        content: Content::Marker,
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
            // The content is set by render, which walks the cells in order
            look: Look {
                content: Content::Plain,
                line: false,
                diagnostic: None,
                selected: selected
                    .contains(&glyph.start())
                    .then_some(Selected::In(mode)),
                cursor: glyph.to_range().contains(&selection.head()).then_some(mode),
            },
            covered,
        }
    }
}

/// Returns the tint covering `byte` in sorted, disjoint `tints`, advancing `cursor` in place.
fn tint_at(
    tints: &[(ops::Range<usize>, Content)],
    cursor: &mut usize,
    byte: usize,
) -> Option<Content> {
    while tints
        .get(*cursor)
        .is_some_and(|(bytes, _)| bytes.end <= byte)
    {
        *cursor += 1;
    }
    let (bytes, content) = tints.get(*cursor)?;
    bytes.contains(&byte).then_some(*content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tint_at_sweeps_sorted_disjoint_ranges_including_gaps_and_empty_ranges() {
        let tints = [
            (0..2, Content::Border),
            (4..4, Content::Marker),
            (4..6, Content::Plain),
            (6..8, Content::Border),
        ];
        let mut cursor = 0;
        let got: Vec<_> = (0..10)
            .map(|byte| tint_at(&tints, &mut cursor, byte))
            .collect();
        assert_eq!(
            got,
            vec![
                Some(Content::Border),
                Some(Content::Border),
                None,
                None,
                Some(Content::Plain),
                Some(Content::Plain),
                Some(Content::Border),
                Some(Content::Border),
                None,
                None,
            ]
        );
    }
}
