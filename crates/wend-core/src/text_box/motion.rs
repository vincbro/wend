use super::{ColumnPolicy, Glyph, Selection, TextBox, wrap::SlotPosition};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Backward,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// Moves one grapheme left or right, following a wrapped line onto its next row.
    Horizontal(Direction),
    /// Moves one row up or down, aiming for the same column.
    Vertical(Direction),
    /// Selects the next or previous word.
    Word(Direction),
    /// Moves to the start or end of the line.
    Line(Direction),
    /// Moves a screen up or down.
    Page(Direction),
    /// Moves to the start or end of the file.
    File(Direction),
    /// Selects the next or previous match of the query the box was given, wrapping around the
    /// text.
    Match(Direction),
}

mod word;
pub(super) use word::WordClass;

impl TextBox {
    /// Moves the selection. With `extend` the anchor stays and only the head moves.
    pub fn move_selection(&mut self, motion: Motion, extend: bool) {
        // Motions read the wrap around the head, make sure both are current
        self.ensure_cursor_visible();
        let moved = match motion {
            Motion::Page(direction) => self.page(direction).map(Selection::point),
            Motion::Horizontal(_)
            | Motion::Vertical(_)
            | Motion::Word(_)
            | Motion::Line(_)
            | Motion::File(_)
            | Motion::Match(_) => self.motion(motion),
        };
        let Some(moved) = moved else {
            return;
        };

        let selection = if extend {
            Selection::new(self.selection.anchor(), moved.head())
        } else {
            moved
        };
        let policy = match motion {
            Motion::Vertical(_) | Motion::Page(_) => ColumnPolicy::Keep,
            Motion::Horizontal(_)
            | Motion::Word(_)
            | Motion::Line(_)
            | Motion::File(_)
            | Motion::Match(_) => ColumnPolicy::Sync,
        };
        if matches!(motion, Motion::Match(_)) {
            self.show_match(selection);
        } else {
            self.set_selection(selection, policy);
        }
        self.check_invariants();
    }

    /// Where a motion would put the selection, without moving it.
    fn motion(&mut self, motion: Motion) -> Option<Selection> {
        Some(match motion {
            Motion::Horizontal(direction) => Selection::point(self.horizontal(direction)?),
            Motion::Vertical(direction) => Selection::point(self.vertical(direction)?),
            Motion::Line(direction) => Selection::point(self.line_edge(direction)),
            Motion::File(direction) => Selection::point(self.file_edge(direction)),
            Motion::Word(Direction::Forward) => self.word_forward()?,
            Motion::Word(Direction::Backward) => self.word_backward()?,
            Motion::Match(direction) => self.match_motion(direction)?,
            // Scrolls the text box, so it can't be worked out without moving
            Motion::Page(_) => return None,
        })
    }

    /// Scrolls a page and returns where the head goes, none if it can't move.
    ///
    /// Forward lands on the row that was last on screen, backward on the row that was first.
    fn page(&mut self, direction: Direction) -> Option<usize> {
        let row = match direction {
            Direction::Forward => self.page_forward()?,
            Direction::Backward => self.page_backward(),
        };
        let head = self.closest_glyph_start(row)?;
        // Already on the edge row, leave the selection as it was, a range included
        (head != self.selection.head()).then_some(head)
    }

    /// Scrolls down a page and returns the row the head lands on, none if no row shows text.
    fn page_forward(&mut self) -> Option<usize> {
        let bottom = self.bottom_row();
        let scrolled = self.scroll(Direction::Forward, bottom);
        let last = self.viewport.wrap().last_row()?;
        if bottom - scrolled <= last {
            return Some(bottom - scrolled);
        }

        // The buffer ends first, its last row is the last one on screen. Undo the scroll so
        // the text box only moves as far as the margin pulls it.
        self.scroll(Direction::Backward, (bottom - last).min(scrolled));
        self.viewport.wrap().last_row()
    }

    /// Scrolls up a page and returns the row the head lands on.
    fn page_backward(&mut self) -> usize {
        let bottom = self.bottom_row();
        let scrolled = self.scroll(Direction::Backward, bottom);
        // The top of the buffer stops the scroll short, the head stops on row 0 then
        scrolled
    }

    fn horizontal(&self, direction: Direction) -> Option<usize> {
        let pos = self.head_position()?;
        if let Some(glyph) = self.viewport.wrap().step(pos, direction) {
            return Some(glyph.start());
        }

        // At the edge of the row, only continue if the line wrapped onto the next row
        let neighbor = neighbor_row(pos.row, direction)?;
        if self.viewport.wrap().row(neighbor)?.metadata.line
            != self.viewport.wrap().row(pos.row)?.metadata.line
        {
            return None;
        }
        // Forward lands on the neighbor's first glyph, backward on its last
        self.viewport
            .wrap()
            .edge_glyph(neighbor, direction)
            .map(Glyph::start)
    }

    fn vertical(&self, direction: Direction) -> Option<usize> {
        let pos = self.head_position()?;
        self.closest_glyph_start(neighbor_row(pos.row, direction)?)
    }

    /// Returns the glyph on `row` at the column up and down aim for, or the closest one to it
    /// on a shorter row.
    fn closest_glyph_start(&self, row: usize) -> Option<usize> {
        let target = SlotPosition::new(self.desired_col, row);
        let glyph = self
            .viewport
            .wrap()
            .glyph_at(target)
            .or_else(|| self.viewport.wrap().step(target, Direction::Backward))
            .or_else(|| self.viewport.wrap().step(target, Direction::Forward))?;
        Some(glyph.start())
    }

    /// Returns the first or last grapheme of the head's line, the line break not included.
    fn line_edge(&self, direction: Direction) -> usize {
        let rope = self.buffer.rope();
        let line = rope.line_of_byte(self.selection.head());
        let start = rope.byte_of_line(line);
        if direction == Direction::Backward {
            return start;
        }

        let end = self.line_end(line);
        // An empty line, stay on its line break
        if end == start {
            return start;
        }
        self.grapheme_start(end - 1)
    }

    fn file_edge(&self, direction: Direction) -> usize {
        match direction {
            Direction::Backward => 0,
            Direction::Forward => {
                let len = self.buffer.rope().byte_len();
                self.grapheme_start(len.saturating_sub(1))
            }
        }
    }
}

/// Returns the row next to `row`, none above the first.
fn neighbor_row(row: usize, direction: Direction) -> Option<usize> {
    match direction {
        Direction::Forward => Some(row + 1),
        Direction::Backward => row.checked_sub(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_box::tests;

    #[test]
    fn page_lands_on_the_edge_row_of_the_screen() {
        assert_pages_onto_edge_row(Direction::Forward);
        assert_pages_onto_edge_row(Direction::Backward);
    }

    /// Pages from the far end of the buffer to the other, checking every press lands on the
    /// row that was last or first on screen before it.
    fn assert_pages_onto_edge_row(direction: Direction) {
        // Wrapped, short and empty lines, a page crosses all of them
        let text = "a line that wraps twice\nb\n\n\tc\n".repeat(5);
        let mut view = tests::text_box(&text, 8, 7);
        if direction == Direction::Backward {
            view.move_selection(Motion::File(Direction::Forward), false);
        }

        // Far enough to run into the other end of the buffer
        for page in 0..30 {
            let edge_row = match direction {
                Direction::Forward => view.viewport.wrap().last_row().unwrap(),
                Direction::Backward => 0,
            };
            let edge = view.viewport.wrap().row(edge_row).unwrap().metadata;
            view.move_selection(Motion::Page(direction), false);
            assert!(
                (edge.from_byte..edge.to_byte).contains(&view.selection.head()),
                "page {page} {direction:?} lands on the edge row"
            );
        }

        let head = view.selection.head();
        let reached_far_end = match direction {
            Direction::Forward => head == text.len(),
            // The first row is 8 bytes, the head keeps the column it aims for
            Direction::Backward => head < 8,
        };
        assert!(
            reached_far_end,
            "paging reaches the far end, stopped on {head}"
        );
    }

    #[test]
    fn page_that_cannot_move_keeps_the_selection() {
        let mut view = tests::text_box("foo bar\nbaz", 20, 5);
        view.move_selection(Motion::Word(Direction::Forward), false);
        let word = view.selection;
        view.move_selection(Motion::Page(Direction::Backward), false);
        assert_eq!(view.selection, word, "already on the top row");
    }
}
