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
}
