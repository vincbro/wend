use super::{ColumnPolicy, Glyph, Selection, Text, wrap::SlotPosition};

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
    /// Selects through the next end of a word, what separates it from the head included.
    WordEnd,
    /// Selects through the paragraph and the blank lines after it, or back to the start of one.
    Paragraph(Direction),
    /// Moves to the start or end of the line.
    Line(Direction),
    /// Moves a screen up or down.
    Page(Direction),
    /// Moves half a screen up or down, the view going along.
    HalfPage(Direction),
    /// Moves to the start or end of the file.
    File(Direction),
    /// Selects from the head through the next of this character.
    Find(char),
    /// Selects from the head up to the next of this character, which is left out.
    Till(char),
    /// Moves to the bracket that pairs with the one the head is on.
    MatchingBracket,
}

mod paragraph;
mod seek;
mod word;
pub(super) use word::WordClass;

impl Text {
    /// Moves the selection. With `extend` the anchor stays and only the head moves.
    pub fn move_selection(&mut self, motion: Motion, extend: bool) {
        // Motions read the wrap around the head, make sure both are current
        self.ensure_cursor_visible();
        let moved = match motion {
            // Both scroll, so where they go can't be worked out without moving
            Motion::Page(direction) => self.page(direction).map(Selection::point),
            Motion::HalfPage(direction) => self.half_page(direction).map(Selection::point),
            Motion::Horizontal(_)
            | Motion::Vertical(_)
            | Motion::Word(_)
            | Motion::WordEnd
            | Motion::Paragraph(_)
            | Motion::Line(_)
            | Motion::File(_)
            | Motion::Find(_)
            | Motion::Till(_)
            | Motion::MatchingBracket => self.motion(motion),
        };
        let Some(moved) = moved else {
            return;
        };

        let selection = self.selection_after_move(moved, extend);
        let policy = match motion {
            Motion::Vertical(_) | Motion::Page(_) | Motion::HalfPage(_) => ColumnPolicy::Keep,
            Motion::Horizontal(_)
            | Motion::Word(_)
            | Motion::WordEnd
            | Motion::Paragraph(_)
            | Motion::Line(_)
            | Motion::File(_)
            | Motion::Find(_)
            | Motion::Till(_)
            | Motion::MatchingBracket => ColumnPolicy::Sync,
        };
        self.set_selection(selection, policy);
        self.check_invariants();
    }

    /// What the selection becomes when a motion lands on `moved`: that, or with `extend` the
    /// anchor stays and only the head goes to it.
    #[must_use]
    pub fn selection_after_move(&self, moved: Selection, extend: bool) -> Selection {
        if extend {
            Selection::new(self.selection.anchor(), moved.head())
        } else {
            moved
        }
    }

    /// Where a motion would put the selection, without moving it. None for one that scrolls.
    fn motion(&mut self, motion: Motion) -> Option<Selection> {
        Some(match motion {
            Motion::Horizontal(direction) => Selection::point(self.horizontal(direction)?),
            Motion::Vertical(direction) => Selection::point(self.vertical(direction)?),
            Motion::Line(direction) => Selection::point(self.line_edge(direction)),
            Motion::File(direction) => Selection::point(self.file_edge(direction)),
            Motion::Word(Direction::Forward) => self.word_forward()?,
            Motion::Word(Direction::Backward) => self.word_backward()?,
            Motion::WordEnd => self.word_end()?,
            Motion::Paragraph(Direction::Forward) => self.paragraph_forward()?,
            Motion::Paragraph(Direction::Backward) => self.paragraph_backward()?,
            Motion::Find(character) => self.find_character(character)?,
            Motion::Till(character) => self.till_character(character)?,
            Motion::MatchingBracket => Selection::point(self.matching_bracket()?),
            Motion::Page(_) | Motion::HalfPage(_) => return None,
        })
    }

    /// Scrolls half a screen and returns where the head goes, none if it can't move.
    ///
    /// The head goes half a screen of rows with the view, so it stays on its row of the screen.
    /// Where the view can't go on, at either end of the text, the head moves on alone.
    fn half_page(&mut self, direction: Direction) -> Option<usize> {
        let from = self.head_position()?.row;
        let half = (self.rect.area.height() / 2).max(1);
        let row = match direction {
            Direction::Forward => {
                let scrolled = self.scroll(Direction::Forward, half);
                // The view stops once the last row of the text is on its bottom row
                let past_end = self
                    .bottom_row()
                    .saturating_sub(self.viewport.wrap().last_row()?);
                let back = self.scroll(Direction::Backward, past_end.min(scrolled));
                (from + half - (scrolled - back)).min(self.viewport.wrap().last_row()?)
            }
            Direction::Backward => {
                let scrolled = self.scroll(Direction::Backward, half);
                from.saturating_sub(half - scrolled)
            }
        };
        let head = self.closest_glyph_start(row)?;
        (head != self.selection.head()).then_some(head)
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
    use proptest::prelude::*;

    use super::*;
    use crate::text::{TextSettings, testing};

    proptest! {
        /// Half a screen is that many lines, as far as there are any, wherever the view was.
        /// A view of one row doesn't move, as with a page.
        #[test]
        fn half_a_page_moves_the_head_by_half_the_rows(
            lines in 1..30_usize,
            rows in 2..9_u16,
            margin in 0..4_usize,
            from in any::<prop::sample::Index>(),
            direction in testing::direction(),
        ) {
            let text = vec!["x"; lines].join("\n");
            let mut view = testing::text(&text, 8, rows);
            view.set_settings(TextSettings { scroll_margin: margin, ..TextSettings::default() });
            let from = from.index(lines);
            view.set_selection(Selection::point(2 * from), ColumnPolicy::Sync);
            let half = usize::from(rows / 2);

            view.move_selection(Motion::HalfPage(direction), false);

            let to = match direction {
                Direction::Forward => (from + half).min(lines - 1),
                Direction::Backward => from.saturating_sub(half),
            };
            prop_assert_eq!(view.selection, Selection::point(2 * to));
        }
    }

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
        let mut view = testing::text(&text, 8, 7);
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
        let mut view = testing::text("foo bar\nbaz", 20, 5);
        view.move_selection(Motion::Word(Direction::Forward), false);
        let word = view.selection;
        view.move_selection(Motion::Page(Direction::Backward), false);
        assert_eq!(view.selection, word, "already on the top row");
    }
}
