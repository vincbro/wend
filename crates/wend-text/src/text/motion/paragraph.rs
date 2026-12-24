//! Paragraphs: the runs of lines with something on them, which blank lines keep apart. A line
//! with whitespace only is blank.

use crate::text::{Selection, Text};

impl Text {
    /// Selects from the head through its paragraph and the blank lines after it, up to where the
    /// next one starts.
    pub(super) fn paragraph_forward(&self) -> Option<Selection> {
        let len = self.buffer.rope().byte_len();
        let head = self.selection.head();
        let next = self.clamped_grapheme_end(head);
        if next >= len {
            return None;
        }
        // On the last grapheme before a paragraph start on the next one, so that repeating the
        // motion walks paragraph by paragraph
        let anchor = if self.starts_paragraph_at(next) {
            next
        } else {
            head
        };
        let rope = self.buffer.rope();
        let end = (rope.line_of_byte(anchor) + 1..rope.line_len())
            .find(|&line| self.starts_paragraph(line))
            .map_or(len, |line| rope.byte_of_line(line));
        Some(Selection::new(anchor, self.grapheme_start(end - 1)))
    }

    /// Selects from the head back to where its paragraph starts, the start of the text when
    /// there is no paragraph before it.
    pub(super) fn paragraph_backward(&self) -> Option<Selection> {
        let rope = self.buffer.rope();
        let head = self.selection.head();
        if head == 0 {
            return None;
        }
        // From a paragraph start, and from past the last grapheme, start on the one before
        let anchor = if head == rope.byte_len() || self.starts_paragraph_at(head) {
            self.grapheme_start(head - 1)
        } else {
            head
        };
        let start = (0..=rope.line_of_byte(anchor))
            .rev()
            .find(|&line| self.starts_paragraph(line))
            .map_or(0, |line| rope.byte_of_line(line));
        Some(Selection::new(anchor, start))
    }

    /// Whether a paragraph starts at `byte`.
    fn starts_paragraph_at(&self, byte: usize) -> bool {
        let rope = self.buffer.rope();
        let line = rope.line_of_byte(byte);
        line < rope.line_len() && rope.byte_of_line(line) == byte && self.starts_paragraph(line)
    }

    /// Whether `line` is the first of a paragraph.
    fn starts_paragraph(&self, line: usize) -> bool {
        !self.is_blank(line) && (line == 0 || self.is_blank(line - 1))
    }

    fn is_blank(&self, line: usize) -> bool {
        self.buffer
            .rope()
            .line(line)
            .chars()
            .all(char::is_whitespace)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use crate::text::{Direction, Motion, testing};

    fn lines() -> impl Strategy<Value = String> {
        let line = prop::sample::select(vec!["a", "bb c", "漢 🦀", "  d", "", "  ", "\t"]);
        let ending = prop::sample::select(vec!["\n", "\r\n"]);
        prop::collection::vec((line, ending), 0..30).prop_map(|lines| {
            lines
                .into_iter()
                .flat_map(|(line, ending)| [line, ending])
                .collect()
        })
    }

    /// Where the lines of `text` that start a paragraph start, the slow way.
    fn paragraph_starts(text: &str) -> Vec<usize> {
        let mut starts = vec![];
        let mut at = 0;
        let mut after_blank = true;
        for line in text.split_inclusive('\n') {
            let is_blank = line.chars().all(char::is_whitespace);
            if after_blank && !is_blank {
                starts.push(at);
            }
            after_blank = is_blank;
            at += line.len();
        }
        starts
    }

    proptest! {
        /// Pressed again and again, `}` selects the text a paragraph at a time, each selection
        /// starting where the one before ended. A first grapheme that is the last before a
        /// paragraph is left behind, as the cursor is on the end of what is there.
        #[test]
        fn forward_walks_the_text_a_paragraph_at_a_time(text in lines()) {
            let mut view = testing::text(&text, 8, 5);
            let starts = paragraph_starts(&text);
            let second = view.clamped_grapheme_end(0);
            let first = if starts.contains(&second) { second } else { 0 };
            let mut ends = vec![];
            let mut covered = first;
            // One press for each paragraph and one for the blank lines before the first
            for _ in 0..=text.len() {
                let before = view.selection();
                view.move_selection(Motion::Paragraph(Direction::Forward), false);
                if view.selection() == before {
                    break;
                }
                let range = view.selected_range();
                prop_assert_eq!(range.start, covered);
                covered = range.end;
                ends.push(range.end);
            }

            let mut expected: Vec<_> = starts.into_iter().filter(|&at| at > first).collect();
            // A single grapheme is all there is, the cursor is on it already
            if second < text.len() {
                expected.push(text.len());
            }
            prop_assert_eq!(ends, expected);
        }

        /// Pressed again and again from the end, `{` goes to every paragraph start on the way
        /// to the start of the text.
        #[test]
        fn backward_goes_to_every_paragraph_start(text in lines()) {
            let mut view = testing::text(&text, 8, 5);
            view.move_selection(Motion::File(Direction::Forward), false);
            let from = view.selection().head();
            let mut heads = vec![];
            for _ in 0..=text.len() {
                let before = view.selection();
                view.move_selection(Motion::Paragraph(Direction::Backward), false);
                if view.selection() == before {
                    break;
                }
                heads.push(view.selection().head());
            }

            let mut expected: Vec<_> = paragraph_starts(&text)
                .into_iter()
                .filter(|&at| at < from)
                .collect();
            if from > 0 && expected.first() != Some(&0) {
                expected.insert(0, 0);
            }
            expected.reverse();
            prop_assert_eq!(heads, expected);
        }
    }
}
