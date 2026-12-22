use std::ops::Range;

use crop::Rope;

/// What happened to a text since the last time it was asked, as a language server wants it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changes {
    /// The text is not what it was, or nothing says how it got here: a file that was just
    /// loaded, a revert, or too many edits to list. The whole text is what there is to go by.
    Replaced,
    /// The edits since, in the order they were made, each one as the text stood after the ones
    /// before it. None means the text is as it was.
    Edits(Box<[Change]>),
}

/// Describes a single edit, so positions held outside the buffer can follow it.
///
/// It only holds lengths, the text itself lives in the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    at: usize,
    removed_len: usize,
    inserted_len: usize,
}

impl Change {
    #[must_use]
    pub(crate) fn new(at: usize, removed_len: usize, inserted_len: usize) -> Self {
        Self {
            at,
            removed_len,
            inserted_len,
        }
    }

    /// The bytes the edit took away, as they were before it.
    #[must_use]
    pub(crate) fn removed(&self) -> Range<usize> {
        self.at..self.at + self.removed_len
    }

    /// How many bytes the edit put where it took the others away.
    #[must_use]
    pub(crate) fn inserted_len(&self) -> usize {
        self.inserted_len
    }

    /// Returns where a byte position from before the edit is after it.
    ///
    /// A position at or inside the edited range moves past the inserted text, so a cursor
    /// stays on the grapheme it was on while typing in front of it.
    #[must_use]
    pub fn map_pos(&self, pos: usize) -> usize {
        let removed_end = self.at + self.removed_len;
        if pos < self.at {
            pos
        } else if pos < removed_end {
            self.at + self.inserted_len
        } else {
            pos - self.removed_len + self.inserted_len
        }
    }

    /// Returns where the end of a range from before the edit is after it.
    ///
    /// An end stays where it is when text is inserted at it, so a range doesn't grow over what
    /// is typed after it, and an end inside removed text moves back to where that started.
    #[must_use]
    pub(crate) fn map_end(&self, end: usize) -> usize {
        if end <= self.at {
            end
        } else if end < self.at + self.removed_len {
            self.at
        } else {
            end - self.removed_len + self.inserted_len
        }
    }
}

/// A place in a text as a row and a column, both counted from 0, the column in bytes from the
/// start of the row, which is how a parser counts them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Point {
    pub(crate) row: usize,
    pub(crate) column: usize,
}

impl Point {
    /// Where `byte` is in `rope`. A place just after a line break is the start of the next row,
    /// also at the end of the text.
    #[must_use]
    pub(crate) fn of(rope: &Rope, byte: usize) -> Self {
        let row = rope.line_of_byte(byte);
        Self {
            row,
            column: byte - rope.byte_of_line(row),
        }
    }

    /// Where `text` ends once it is put in at `self`.
    #[must_use]
    pub(crate) fn after(self, text: &str) -> Self {
        match text.rfind('\n') {
            None => Self {
                row: self.row,
                column: self.column + text.len(),
            },
            Some(last_break) => Self {
                row: self.row + text.matches('\n').count(),
                column: text.len() - last_break - 1,
            },
        }
    }
}

/// A [`Change`] with where it was in rows and columns, which only the text from before the edit
/// can say, so it is made when the edit is. What follows a text edit by edit, as a parser does,
/// needs them, and the lengths of a `Change` are not enough.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Located {
    change: Change,
    start: Point,
    old_end: Point,
    new_end: Point,
}

impl Located {
    /// Describes replacing `range` of `rope`, the text from before the replace, with `text`.
    #[must_use]
    pub(crate) fn new(rope: &Rope, range: &Range<usize>, text: &str) -> Self {
        let start = Point::of(rope, range.start);
        let old_end = if range.is_empty() {
            start
        } else {
            Point::of(rope, range.end)
        };
        Self {
            change: Change::new(range.start, range.len(), text.len()),
            start,
            old_end,
            new_end: start.after(text),
        }
    }

    #[must_use]
    pub(crate) fn change(&self) -> Change {
        self.change
    }

    /// Where the edit starts, which is the same place in the text from before it and after it.
    #[must_use]
    pub(crate) fn start(&self) -> Point {
        self.start
    }

    /// Where the bytes it took away ended, in the text from before it.
    #[must_use]
    pub(crate) fn old_end(&self) -> Point {
        self.old_end
    }

    /// Where the bytes it put in end, in the text after it.
    #[must_use]
    pub(crate) fn new_end(&self) -> Point {
        self.new_end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_pos_insert() {
        // "ab|cd" insert "XY" at 2
        let change = Change::new(2, 0, 2);
        assert_eq!(change.map_pos(1), 1, "before");
        assert_eq!(change.map_pos(2), 4, "at, moves past the inserted text");
        assert_eq!(change.map_pos(3), 5, "after");
    }

    #[test]
    fn map_end_stays_out_of_what_is_typed_and_removed() {
        let insert = Change::new(2, 0, 2);
        assert_eq!(insert.map_end(2), 2, "typed at the end is not part of it");
        assert_eq!(insert.map_end(3), 5, "typed inside it is");

        let replace = Change::new(2, 2, 1);
        assert_eq!(replace.map_end(3), 2, "inside moves back to the start");
        assert_eq!(replace.map_end(4), 3, "right after takes the replacement");
    }

    #[test]
    fn map_pos_replace() {
        // "ab[cd]ef" replace "cd" with "X"
        let change = Change::new(2, 2, 1);
        assert_eq!(change.map_pos(1), 1, "before");
        assert_eq!(change.map_pos(2), 3, "at");
        assert_eq!(change.map_pos(3), 3, "inside");
        assert_eq!(change.map_pos(4), 3, "right after");
        assert_eq!(change.map_pos(5), 4, "after");
    }

    #[test]
    fn map_pos_delete() {
        // "ab[cd]ef" delete "cd"
        let change = Change::new(2, 2, 0);
        assert_eq!(change.map_pos(3), 2, "inside snaps to the start");
        assert_eq!(change.map_pos(4), 2, "right after");
        assert_eq!(change.map_pos(5), 3, "after");
    }

    fn point(row: usize, column: usize) -> Point {
        Point { row, column }
    }

    #[test]
    fn a_point_counts_rows_and_the_bytes_of_the_column() {
        // é is two bytes
        let rope = Rope::from("éa\nb\n");
        assert_eq!(Point::of(&rope, 0), point(0, 0));
        assert_eq!(Point::of(&rope, 2), point(0, 2), "columns are bytes");
        assert_eq!(
            Point::of(&rope, 4),
            point(1, 0),
            "after a break is the next row"
        );
        assert_eq!(Point::of(&rope, 6), point(2, 0), "also at the end");
    }

    #[test]
    fn text_put_in_ends_where_its_last_row_does() {
        let start = point(3, 5);
        assert_eq!(start.after(""), start);
        assert_eq!(start.after("ab"), point(3, 7), "on the same row");
        assert_eq!(
            start.after("X\nYZ\nW"),
            point(5, 1),
            "two rows down, one byte in"
        );
        assert_eq!(
            start.after("é\n"),
            point(4, 0),
            "a break at the end starts a row"
        );
    }

    #[test]
    fn a_located_change_inside_a_line() {
        // "ab|cd\nef" insert "XY" at 2
        let rope = Rope::from("abcd\nef");
        let located = Located::new(&rope, &(2..2), "XY");
        assert_eq!(located.change(), Change::new(2, 0, 2));
        assert_eq!(located.start(), point(0, 2));
        assert_eq!(located.old_end(), point(0, 2));
        assert_eq!(located.new_end(), point(0, 4));
    }

    #[test]
    fn a_located_change_that_takes_lines_away_measures_the_old_end_in_the_old_text() {
        // "a[b\ncd\ne]f" delete b..e, the old end is on the third row
        let rope = Rope::from("ab\ncd\nef");
        let located = Located::new(&rope, &(1..7), "");
        assert_eq!(located.start(), point(0, 1));
        assert_eq!(located.old_end(), point(2, 1));
        assert_eq!(located.new_end(), point(0, 1));
    }
}
