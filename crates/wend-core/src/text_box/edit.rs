use std::{mem, ops};

use crop::Rope;

use super::{ColumnPolicy, Selection, TextBox, limits};
use crate::actions::TextEdit;

/// A step of depth for a line that is indented with spaces.
const INDENT: &str = "    ";

impl TextBox {
    /// The only way the user changes the text, which a read-only box refuses. The selection
    /// follows the edit.
    fn edit(&mut self, range: ops::Range<usize>, text: &str) {
        if self.is_read_only() {
            return;
        }
        let text = self.within_line_limit(&range, text);
        let change = self.buffer.edit(range, text);
        self.viewport.mark_dirty();
        self.set_selection(self.selection.map(change), ColumnPolicy::Sync);
    }

    /// Makes every edit of `edits`, which are all of the text as it is now and don't overlap, so
    /// that the selection follows them as it follows one. A read-only box refuses them.
    ///
    /// They are made from the last to the first, so no edit moves the ones still to be made, and
    /// of several at one place the one that came first ends up first.
    pub(crate) fn apply_edits(&mut self, edits: &[TextEdit]) {
        let mut ordered: Vec<&TextEdit> = edits.iter().collect();
        ordered.sort_by_key(|edit| edit.range.start);
        for edit in ordered.into_iter().rev() {
            self.edit(edit.range.clone(), &edit.text);
        }
        self.check_invariants();
    }

    /// Inserts in front of the selection. A line break starts the next line where the work goes
    /// on, see `push_indent_after`.
    pub fn insert(&mut self, key: char) {
        if key == '\n' && !self.is_read_only() {
            self.break_line();
            return;
        }
        let mut buf = [0; 4];
        let text = key.encode_utf8(&mut buf);
        let at = self.selection.start();
        self.edit(at..at, text);
        self.check_invariants();
    }

    /// Deletes the grapheme before the selection, joins lines when at the start of one.
    pub fn delete(&mut self) {
        let to_byte = self.selection.start();
        if to_byte == 0 {
            return;
        }
        // Asked for from the byte before, as `crop` can't walk back over every emoji sequence
        let len = to_byte - self.grapheme_start(to_byte - 1);
        self.edit(to_byte - len..to_byte, "");
        self.check_invariants();
    }

    /// Deletes everything the selection covers and collapses onto what follows.
    pub fn delete_selection(&mut self) {
        let range = self.selection_range();
        if range.is_empty() {
            return;
        }
        // Both ends are inside the deleted range, so they map onto its start
        self.edit(range, "");
        self.check_invariants();
    }

    /// Opens a new line below the head's line and puts the cursor on it.
    pub fn new_line(&mut self) {
        let line = self.buffer.rope().line_of_byte(self.selection.head());
        let line_end = self.line_end(line);

        let mut text = mem::take(&mut self.edit_scratch);
        text.clear();
        text.push('\n');
        let indent_len = self.push_indent_after(line_end, &mut text);
        let before = self.buffer.rope().byte_len();
        self.edit(line_end..line_end, &text);
        self.edit_scratch = text;
        if self.buffer.rope().byte_len() == before {
            // The line limit refused the break, so there is no line to go to
            self.check_invariants();
            return;
        }
        self.set_selection(
            Selection::point(line_end + 1 + indent_len),
            ColumnPolicy::Sync,
        );
        self.check_invariants();
    }

    /// Opens a new line above the head's line and puts the cursor on it.
    pub fn new_line_above(&mut self) {
        let line = self.buffer.rope().line_of_byte(self.selection.head());
        let line_start = self.buffer.rope().byte_of_line(line);

        // As deep as the line it opens in front of, which is not the line it comes after
        let mut text = mem::take(&mut self.edit_scratch);
        text.clear();
        let indent_len = self.push_indent_of(line, &mut text);
        text.push('\n');
        let before = self.buffer.rope().byte_len();
        self.edit(line_start..line_start, &text);
        self.edit_scratch = text;
        if self.buffer.rope().byte_len() == before {
            // The line limit refused the break, so there is no line to go to
            self.check_invariants();
            return;
        }
        self.set_selection(
            Selection::point(line_start + indent_len),
            ColumnPolicy::Sync,
        );
        self.check_invariants();
    }

    /// Appends the blanks `line` starts with to `out` and returns how many bytes were pushed.
    fn push_indent_of(&self, line: usize, out: &mut String) -> usize {
        let before = out.len();
        let start = self.buffer.rope().byte_of_line(line);
        let end = self.line_end(line);
        out.extend(
            self.buffer
                .rope()
                .byte_slice(start..end)
                .chars()
                .take_while(|&c| c == ' ' || c == '\t'),
        );
        out.len() - before
    }

    /// Appends one indent step to `out` when the last non-blank character before `at` on `line`
    /// opens a block (`{`, `(` or `[`), returning whether it did.
    fn push_opener_step(
        &self,
        line: usize,
        at: usize,
        base_start: usize,
        out: &mut String,
    ) -> bool {
        let rope = self.buffer.rope();
        let opens = rope
            .byte_slice(rope.byte_of_line(line)..at)
            .chars()
            .rev()
            .find(|c| !c.is_whitespace())
            .is_some_and(|c| matches!(c, '{' | '(' | '['));
        if opens {
            let step = if out[base_start..].starts_with(' ') {
                INDENT
            } else {
                "\t"
            };
            out.push_str(step);
        }
        opens
    }

    /// Appends the blanks a line started at byte `at` begins with to `out`, which is the line's
    /// own and one more when what is before `at` on it opens something: `{`, `(` or `[`. Returns
    /// how many bytes were pushed.
    fn push_indent_after(&self, at: usize, out: &mut String) -> usize {
        let line = self.buffer.rope().line_of_byte(at);
        let start = out.len();
        self.push_indent_of(line, out);
        self.push_opener_step(line, at, start, out);
        out.len() - start
    }

    /// Breaks the line at the cursor and goes on at the depth the work is at. A break between
    /// an opener and its closer puts the closer on a line of its own.
    fn break_line(&mut self) {
        let at = self.selection.start();
        let line = self.buffer.rope().line_of_byte(at);
        let mut text = mem::take(&mut self.edit_scratch);
        text.clear();
        text.push('\n');
        let base_start = text.len();
        let base_len = self.push_indent_of(line, &mut text);
        let opens = self.push_opener_step(line, at, base_start, &mut text);
        let indent_len = text.len() - base_start;
        let closes = opens
            && self
                .buffer
                .rope()
                .byte_slice(at..)
                .chars()
                .next()
                .is_some_and(|c| matches!(c, '}' | ')' | ']'));
        if closes {
            text.push('\n');
            text.extend_from_within(base_start..base_start + base_len);
        }
        let before = self.buffer.rope().byte_len();
        self.edit(at..at, &text);
        self.edit_scratch = text;
        if self.buffer.rope().byte_len() != before {
            self.set_selection(Selection::point(at + 1 + indent_len), ColumnPolicy::Sync);
        }
        self.check_invariants();
    }

    /// Returns the start of `text` that fits the line limit once it replaces `range`: all of it
    /// without a limit, otherwise up to the first line break that would go over.
    fn within_line_limit<'a>(&self, range: &ops::Range<usize>, text: &'a str) -> &'a str {
        let Some(limit) = self.limits.line_limit() else {
            return text;
        };
        let rope = self.buffer.rope();
        let removed = rope.line_of_byte(range.end) - rope.line_of_byte(range.start);
        let kept = limits::visible_lines(rope).saturating_sub(removed).max(1);
        let room = limit.get().saturating_sub(kept);
        let Some((at, _)) = text.match_indices('\n').nth(room) else {
            return text;
        };
        // A CRLF is one break, so the carriage return goes with it
        let text = &text[..at];
        text.strip_suffix('\r').unwrap_or(text)
    }

    /// Cuts off the text past the line limit. The buffer's clean text is left as it is, so this
    /// is what a revert or a new file has to do again.
    pub(super) fn clip_to_line_limit(&mut self) {
        let Some(limit) = self.limits.line_limit() else {
            return;
        };
        if limits::visible_lines(self.buffer.rope()) <= limit.get() {
            return;
        }
        let from = self.line_end(limit.get() - 1);
        let to = self.buffer.rope().byte_len();
        self.buffer.edit(from..to, "");
    }

    /// Throws away every edit since the file was last loaded or saved.
    pub fn revert(&mut self) {
        if self.is_read_only() {
            return;
        }
        self.buffer.revert();
        self.clip_to_line_limit();
        self.viewport.mark_dirty();
        // There is no change to map through, keep the same bytes as close as the text allows
        self.set_selection(self.selection, ColumnPolicy::Sync);
        self.check_invariants();
    }

    /// The text, without making it the clean state.
    #[must_use]
    pub fn text(&self) -> Rope {
        self.buffer.rope().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        buffer::Buffer,
        config::{Config, Target},
        frame::{Area, Rect},
        input::Mode,
        text_box::tests,
    };

    #[test]
    fn delete_selection_collapses_onto_start() {
        let mut view = tests::text_box("hello world", 20, 5);
        view.set_selection(Selection::new(0, 4), ColumnPolicy::Sync);
        view.delete_selection();
        assert_eq!(
            view.buffer.rope().to_string(),
            " world",
            "the selected hello is gone"
        );
        assert_eq!(
            view.selection,
            Selection::point(0),
            "the cursor takes its place"
        );
    }

    #[test]
    fn delete_selection_handles_wide_graphemes() {
        let mut view = tests::text_box("a😀b", 20, 5);
        view.set_selection(Selection::point(1), ColumnPolicy::Sync);
        view.delete_selection();
        assert_eq!(
            view.buffer.rope().to_string(),
            "ab",
            "the whole emoji is deleted, not half of it"
        );
        assert_eq!(view.selection, Selection::point(1), "the cursor stays on b");
    }

    #[test]
    fn delete_removes_a_whole_emoji_sequence() {
        // The family is three emoji joined by two zero-width joiners, one grapheme
        let family = "👨\u{200d}👩\u{200d}👧";
        let mut view = tests::text_box(&format!("a{family}b"), 20, 5);
        view.set_selection(Selection::point(1 + family.len()), ColumnPolicy::Sync);
        view.delete();
        assert_eq!(
            view.buffer.rope().to_string(),
            "ab",
            "all of the family goes"
        );
        assert_eq!(view.selection, Selection::point(1), "the cursor stays on b");
    }

    #[test]
    fn delete_removes_an_emoji_sequence_that_is_off_screen() {
        let family = "👨\u{200d}👩\u{200d}👧";
        let text = format!("{family}\n\n\n\n\n\n\nx");
        let mut view = tests::text_box(&text, 20, 2);
        // The head scrolls the text box down, which leaves the anchor behind the family off screen
        let selection = Selection::new(family.len(), text.len() - 1);
        view.set_selection(selection, ColumnPolicy::Sync);
        assert!(
            view.viewport.wrap().find_byte(family.len()).is_none(),
            "the anchor is off screen"
        );
        view.delete();
        assert_eq!(
            view.buffer.rope().to_string(),
            "\n\n\n\n\n\n\nx",
            "the whole family is gone"
        );
    }
    fn insert_box(text: &str, at: usize) -> TextBox {
        let mut text_box = TextBox::new(
            Rect::new(0, 0, Area::new(40, 10)),
            &Config::default(),
            Target::Scratch,
        )
        .unwrap();
        drop(text_box.open_buffer(Buffer::from(text)));
        text_box.set_mode(Mode::Insert);
        text_box.set_selection(Selection::point(at), ColumnPolicy::Sync);
        text_box
    }

    fn typed(text: &str, at: usize, key: char) -> (String, usize) {
        let mut text_box = insert_box(text, at);
        text_box.insert(key);
        (
            text_box.buffer().rope().to_string(),
            text_box.selection().head(),
        )
    }

    #[test]
    fn a_break_goes_on_at_the_depth_of_the_line() {
        assert_eq!(typed("    a", 5, '\n'), ("    a\n    ".into(), 10));
        assert_eq!(typed("\ta", 2, '\n'), ("\ta\n\t".into(), 4));
    }

    #[test]
    fn a_break_after_an_opener_goes_one_deeper() {
        assert_eq!(typed("fn f() {", 8, '\n'), ("fn f() {\n\t".into(), 10));
        assert_eq!(typed("  v(", 4, '\n'), ("  v(\n      ".into(), 11));
    }

    #[test]
    fn a_break_between_an_opener_and_its_closer_puts_the_closer_below() {
        assert_eq!(typed("{}", 1, '\n'), ("{\n\t\n}".into(), 3));
    }

    #[test]
    fn a_line_opened_below_or_above_has_the_depth_it_needs() {
        let mut below = insert_box("  if x {\n  }", 3);
        below.new_line();
        assert_eq!(below.buffer().rope().to_string(), "  if x {\n      \n  }");
        assert_eq!(below.selection().head(), 15);

        let mut above = insert_box("a\n  b", 3);
        above.new_line_above();
        assert_eq!(above.buffer().rope().to_string(), "a\n  \n  b");
        assert_eq!(above.selection().head(), 4);
    }
}
