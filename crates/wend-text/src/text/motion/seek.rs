//! Motions that go to a character: the next of one, and the bracket that pairs with another.

use crate::text::{Direction, Selection, Text};

impl Text {
    /// Selects from the head through the next `character` after it, on any line.
    pub(super) fn find_character(&self, character: char) -> Option<Selection> {
        let head = self.selection.head();
        let found = self.next_of(character, self.clamped_grapheme_end(head))?;
        Some(Selection::new(head, found))
    }

    /// Selects from the head up to the next `character`, which is left out. One right after the
    /// head is passed over, so that the motion moves when it is repeated.
    pub(super) fn till_character(&self, character: char) -> Option<Selection> {
        let head = self.selection.head();
        let after = self.clamped_grapheme_end(head);
        let found = self.next_of(character, self.clamped_grapheme_end(after))?;
        // What is found can be in the middle of a grapheme, as `\n` is in `\r\n`, so the one to
        // stop at is the one before where that starts
        let before = self.grapheme_start(found) - 1;
        Some(Selection::new(head, self.grapheme_start(before)))
    }

    /// Where the first `character` at or after `from` is.
    fn next_of(&self, character: char, from: usize) -> Option<usize> {
        let mut at = from;
        self.buffer
            .rope()
            .byte_slice(from..)
            .chars()
            .find_map(|found| {
                let start = at;
                at += found.len_utf8();
                (found == character).then_some(start)
            })
    }

    /// Where the bracket is that pairs with the one the head is on: `()`, `[]` or `{}`, counted
    /// in the text alone, so one in a string or a comment counts as any other.
    pub(super) fn matching_bracket(&self) -> Option<usize> {
        let rope = self.buffer.rope();
        let head = self.selection.head();
        if head >= rope.byte_len() {
            return None;
        }
        let this = rope.byte(head);
        let (other, direction) = match this {
            b'(' => (b')', Direction::Forward),
            b'[' => (b']', Direction::Forward),
            b'{' => (b'}', Direction::Forward),
            b')' => (b'(', Direction::Backward),
            b']' => (b'[', Direction::Backward),
            b'}' => (b'{', Direction::Backward),
            _ => return None,
        };
        // A bracket is one byte, which is never part of a longer character
        match direction {
            Direction::Forward => {
                closing(rope.byte_slice(head + 1..).bytes(), this, other).map(|at| head + 1 + at)
            }
            Direction::Backward => {
                closing(rope.byte_slice(..head).bytes().rev(), this, other).map(|at| head - 1 - at)
            }
        }
    }
}

/// How many bytes into `bytes` the `other` is that closes an `open` before them, the pairs in
/// between passed over.
fn closing(bytes: impl Iterator<Item = u8>, open: u8, other: u8) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, byte) in bytes.enumerate() {
        if byte == open {
            depth += 1;
        } else if byte == other {
            let Some(outer) = depth.checked_sub(1) else {
                return Some(at);
            };
            depth = outer;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use unicode_segmentation::UnicodeSegmentation;

    use super::*;
    use crate::text::{ColumnPolicy, Motion, testing};

    /// Lines of brackets and a few other things, ASCII so that every byte is a grapheme.
    fn brackets() -> impl Strategy<Value = String> {
        let piece = prop::sample::select(vec!["(", ")", "[", "]", "{", "}", "a", " ", "\n"]);
        prop::collection::vec(piece, 1..60).prop_map(|pieces| pieces.concat())
    }

    /// Text with graphemes of more than one byte and of more than one character.
    fn graphemes() -> impl Strategy<Value = String> {
        let piece = prop::sample::select(vec![
            "(", ")", "a", " ", "\n", "\r\n", "漢", "e", "e\u{301}",
        ]);
        prop::collection::vec(piece, 1..40).prop_map(|pieces| pieces.concat())
    }

    /// The pairs of `text`, each kind matched by a stack of its own.
    fn pairs(text: &str) -> Vec<(usize, usize)> {
        [('(', ')'), ('[', ']'), ('{', '}')]
            .into_iter()
            .flat_map(|(open, close)| pairs_of(text, open, close))
            .collect()
    }

    fn pairs_of(text: &str, open: char, close: char) -> Vec<(usize, usize)> {
        let mut opened = vec![];
        let mut pairs = vec![];
        for (at, character) in text.char_indices() {
            if character == open {
                opened.push(at);
            }
            if character == close {
                pairs.extend(opened.pop().map(|from| (from, at)));
            }
        }
        pairs
    }

    proptest! {
        #[test]
        fn a_bracket_leads_to_its_pair_and_back(text in brackets(), at in any::<prop::sample::Index>()) {
            let at = at.index(text.len());
            let mut view = testing::text(&text, 8, 5);
            view.set_selection(Selection::point(at), ColumnPolicy::Sync);
            let partner = pairs(&text).into_iter().find_map(|(from, to)| {
                if from == at {
                    Some(to)
                } else {
                    (to == at).then_some(from)
                }
            });

            view.move_selection(Motion::MatchingBracket, false);
            prop_assert_eq!(view.selection(), Selection::point(partner.unwrap_or(at)));
            view.move_selection(Motion::MatchingBracket, false);
            prop_assert_eq!(view.selection(), Selection::point(at));
        }

        #[test]
        fn a_character_is_found_where_it_comes_next(
            text in graphemes(),
            at in any::<prop::sample::Index>(),
            character in prop::sample::select(vec![
                '(', ')', 'a', ' ', '\n', '\r', '漢', 'e', '\u{301}', 'z',
            ]),
        ) {
            // Where each grapheme starts: the head is on one, and so is what a motion selects
            let starts: Vec<usize> = text.grapheme_indices(true).map(|(start, _)| start).collect();
            let at = at.index(starts.len());
            // The grapheme of the first `character` in or after the grapheme `from`
            let next = |from: usize| {
                let from = *starts.get(from)?;
                let found = from + text[from..].find(character)?;
                Some(starts.partition_point(|&start| start <= found) - 1)
            };
            let mut view = testing::text(&text, 8, 5);
            let head = Selection::point(starts[at]);

            view.set_selection(head, ColumnPolicy::Sync);
            view.move_selection(Motion::Find(character), false);
            let found = next(at + 1).map_or(head, |to| Selection::new(starts[at], starts[to]));
            prop_assert_eq!(view.selection(), found);

            view.set_selection(head, ColumnPolicy::Sync);
            view.move_selection(Motion::Till(character), false);
            let till = next(at + 2)
                .map_or(head, |to| Selection::new(starts[at], starts[to - 1]));
            prop_assert_eq!(view.selection(), till);
        }
    }
}
