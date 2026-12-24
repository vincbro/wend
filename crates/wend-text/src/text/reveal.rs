//! What a box that lies over a text asks of it, which has nothing to do with what the box is: to
//! go back to where the text looked and to keep what is shown clear of what covers the bottom
//! rows.

use std::ops::Range;

use super::{ColumnPolicy, Direction, Selection, Text, wrap::ScrollOffset};

/// Where a text looks: its selection and how far it is scrolled. An owner reads it to put it
/// back later.
#[derive(Debug, Clone, Copy)]
pub struct Viewpoint {
    selection: Selection,
    scroll: ScrollOffset,
}

impl Viewpoint {
    #[must_use]
    pub fn selection(self) -> Selection {
        self.selection
    }
}

impl Text {
    /// Where the text looks now, to go back to with `restore_viewpoint`.
    #[must_use]
    pub fn viewpoint(&self) -> Viewpoint {
        Viewpoint {
            selection: self.selection,
            scroll: self.viewport.wrap().scroll_offset(),
        }
    }

    /// Puts the selection and the scroll back to what `viewpoint` was.
    pub fn restore_viewpoint(&mut self, viewpoint: Viewpoint) {
        self.rebuild_at(viewpoint.scroll);
        self.set_selection(viewpoint.selection, ColumnPolicy::Sync);
    }

    /// Says that the last `rows` rows of the text are covered by something drawn over it, so
    /// what is revealed is kept clear of them. It changes nothing that is drawn, and none says
    /// nothing is covered.
    pub fn set_covered_rows(&mut self, rows: u16) {
        self.covered_rows = rows;
    }

    /// How many rows at the bottom `set_covered_rows` said are covered.
    #[must_use]
    pub fn covered_rows(&self) -> u16 {
        self.covered_rows
    }

    /// Whether the text on `row` is under what covers the bottom rows, where it can't be read.
    fn is_covered(&self, row: usize) -> bool {
        let first = self
            .rect
            .area
            .height()
            .saturating_sub(usize::from(self.covered_rows));
        self.covered_rows > 0 && row >= first
    }

    #[must_use]
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Selects the text of `range`, or puts the cursor at it when it is empty, and scrolls it
    /// into view. The range is of the text as it is now.
    pub fn select_range(&mut self, range: &Range<usize>) {
        let selection = if range.end > range.start {
            self.range_selection(range, Direction::Forward)
        } else {
            Selection::point(range.start)
        };
        self.reveal(selection);
        self.check_invariants();
    }

    /// The bytes of the grapheme the selection starts on, empty at the end of the text.
    #[must_use]
    pub fn first_selected(&self) -> Range<usize> {
        let start = self.selection.start();
        start..self.clamped_grapheme_end(start)
    }

    /// Puts the selection back to what it was, which the owner took with `selection`.
    pub fn restore_selection(&mut self, selection: Selection) {
        self.set_selection(selection, ColumnPolicy::Sync);
        self.check_invariants();
    }

    /// Puts the cursor at the start of `line`, counted from 1, or the last line when there are
    /// fewer. A line that is off screen is scrolled to the middle.
    pub fn go_to_line(&mut self, line: usize) {
        let rope = self.buffer.rope();
        let line = line
            .saturating_sub(1)
            .min(rope.line_len().saturating_sub(1));
        let byte = if rope.line_len() == 0 {
            0
        } else {
            rope.byte_of_line(line)
        };
        self.reveal(Selection::point(byte));
    }

    /// The selection of the whole of `range`: the head is where a motion in `direction` ends, so
    /// it is the last grapheme going forward and the first going backward.
    #[must_use]
    pub fn range_selection(&self, range: &Range<usize>, direction: Direction) -> Selection {
        let last = self.grapheme_start(range.end - 1);
        match direction {
            Direction::Forward => Selection::new(range.start, last),
            Direction::Backward => Selection::new(last, range.start),
        }
    }

    /// Selects `selection` and scrolls to put it in the middle of the text when its head was off
    /// screen or under the covered rows. One that is already in view stays where it is, so the
    /// text doesn't jump for what is already readable.
    pub fn reveal(&mut self, selection: Selection) {
        self.refresh_wrap();
        let covered = self
            .viewport
            .wrap()
            .find_byte(selection.head())
            .is_none_or(|pos| self.is_covered(pos.row));
        self.set_selection(selection, ColumnPolicy::Sync);
        if covered {
            self.center_head();
        }
        self.check_invariants();
    }

    /// Scrolls so the head is on the middle row, as far as the text allows: a head near the start
    /// or the end of the text stays where it is.
    fn center_head(&mut self) {
        let Some(pos) = self.head_position() else {
            return;
        };
        let middle = self.rect.area.height() / 2;
        if pos.row > middle {
            self.scroll(Direction::Forward, pos.row - middle);
        } else {
            self.scroll(Direction::Backward, middle - pos.row);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use wend_term::{
        canvas::Element,
        frame::{Area, Rect},
    };

    use super::*;
    use crate::{buffer::Buffer, text::TextSettings};

    /// A text `cols` columns wide and `rows` tall that shows `text`, with no scroll margin.
    fn text(text: &str, cols: u16, rows: u16) -> Text {
        let settings = TextSettings {
            scroll_margin: 0,
            ..TextSettings::default()
        };
        let mut shown = Text::new(Rect::new(0, 0, Area::new(cols, rows)), settings);
        shown.open_buffer(Buffer::from(text));
        shown
    }

    /// Lines `line 0` to `line 29`.
    fn lines() -> String {
        let mut lines = String::new();
        for number in 0..30 {
            writeln!(lines, "line {number}").unwrap();
        }
        lines
    }

    fn row_of_head(text: &Text) -> usize {
        text.head_row_and_line().expect("the head is on screen").0
    }

    #[test]
    fn what_is_revealed_under_covered_rows_is_put_in_the_middle() {
        let lines = lines();
        let at = lines.find("line 17").unwrap();
        let mut plain = text(&lines, 20, 20);
        let mut covered = text(&lines, 20, 20);
        covered.set_covered_rows(3);

        plain.select_range(&(at..at + 7));
        covered.select_range(&(at..at + 7));

        assert_eq!(row_of_head(&plain), 17, "in view, so it stays where it is");
        assert_eq!(
            row_of_head(&covered),
            10,
            "row 17 is under the last 3 rows, so it is put in the middle"
        );
    }

    #[test]
    fn covered_rows_change_nothing_that_is_drawn() {
        let mut shown = text("abc", 20, 10);
        shown.mark_drawn();

        shown.set_covered_rows(4);

        assert!(!shown.is_dirty(), "nothing is drawn differently");
        assert_eq!(shown.covered_rows(), 4);
    }

    #[test]
    fn a_viewpoint_puts_back_the_selection_and_the_scroll() {
        let lines = lines();
        let mut shown = text(&lines, 20, 5);
        shown.select_range(&(10..14));
        let before = shown.viewpoint();
        let rope_before = shown.buffer().rope().to_string();

        shown.go_to_line(25);
        shown.restore_viewpoint(before);

        assert_eq!(shown.selection(), before.selection(), "the selection");
        assert_eq!(
            shown.viewport.wrap().scroll_offset(),
            before.scroll,
            "the scroll"
        );
        assert_eq!(shown.buffer().rope().to_string(), rope_before);
    }
}
