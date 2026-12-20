//! What a language server offers to do about the text, as the frontend hands it to the editor.
//!
//! Every place is a byte offset of the document the request was made for, at the version it was
//! made for. The frontend turns what a server says in lines and columns into bytes, so the editor
//! never learns what a server counts in.

use std::{fmt::Write, ops::Range};

use crop::Rope;

use crate::diagnostics::Severity;

/// Replaces the bytes of `range` with `text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub text: Box<str>,
}

/// A diagnostic a code action is asked about, which tells the server what the user is looking at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub range: Range<usize>,
    pub severity: Severity,
    pub message: Box<str>,
    pub source: Option<Box<str>>,
    pub code: Option<Box<str>>,
}

/// What a code action does to the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Replaces text of the document it was asked for, and nothing else. The edits don't overlap.
    Edits(Box<[TextEdit]>),
    /// Does more than that, or something the editor can't do yet, and why, in words for the user.
    Beyond(Box<str>),
}

/// One thing a server offers to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeAction {
    pub title: Box<str>,
    /// What it is for, such as `quickfix` or `refactor.extract`.
    pub kind: Option<Box<str>>,
    /// Whether the server says it is the one to pick of those that fix the same thing.
    pub is_preferred: bool,
    pub change: Change,
}

/// What came of asking a language server what it can do about a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionsAnswer {
    /// What it offers, never empty.
    Actions(Box<[CodeAction]>),
    /// It offers nothing.
    Nothing,
    /// It could not be asked or could not answer, and why, in words for the user.
    Unavailable(Box<str>),
}

/// Why `edits` can't be applied to a text of `len` bytes, none when they can. The text it is
/// checked against is the one the edits were made for.
#[must_use]
pub fn check_edits(edits: &[TextEdit], text: &Rope) -> Option<&'static str> {
    let len = text.byte_len();
    let is_inside = |edit: &TextEdit| {
        edit.range.start <= edit.range.end
            && edit.range.end <= len
            && text.is_char_boundary(edit.range.start)
            && text.is_char_boundary(edit.range.end)
    };
    if !edits.iter().all(is_inside) {
        return Some("an edit is outside the text");
    }
    let mut ordered: Vec<&TextEdit> = edits.iter().collect();
    ordered.sort_by_key(|edit| edit.range.start);
    let overlaps = ordered
        .windows(2)
        .any(|pair| pair[1].range.start < pair[0].range.end);
    overlaps.then_some("two edits change the same text")
}

/// The most lines of change a preview lists, so an action that rewrites a whole file is
/// previewed in a moment and fits a window.
const PREVIEW_LINES: usize = 200;

/// What `edits` would change in `text`, as the lines they take away after a `-` and the lines
/// they put in after a `+`, each place under a line that says where it is. The edits are of
/// `text` and are checked with `check_edits`.
#[must_use]
pub fn preview(edits: &[TextEdit], text: &Rope) -> String {
    let mut ordered: Vec<&TextEdit> = edits.iter().collect();
    ordered.sort_by_key(|edit| edit.range.start);
    let mut out = String::new();
    let mut lines = 0;
    for edit in ordered {
        let hunk = Hunk::of(edit, text);
        let room = PREVIEW_LINES.saturating_sub(lines);
        if hunk.is_empty() {
            continue;
        }
        if room == 0 {
            lines += hunk.len();
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        lines += hunk.write(room, &mut out);
    }
    let hidden = lines.saturating_sub(PREVIEW_LINES);
    if hidden > 0 {
        write!(out, "\n... {hidden} more lines").expect("writing to a string can't fail");
    }
    out
}

/// The lines one edit takes away and puts in, once the lines both have are left out.
struct Hunk {
    /// Where it starts, counted from 1.
    line: usize,
    removed: Box<[Box<str>]>,
    added: Box<[Box<str>]>,
}

impl Hunk {
    fn of(edit: &TextEdit, text: &Rope) -> Self {
        let first = text.line_of_byte(edit.range.start);
        let last = text.line_of_byte(edit.range.end);
        let from = text.byte_of_line(first);
        // The end of a text that ends in a line break is on a line that isn't there
        let to = if last < text.line_len() {
            text.byte_of_line(last) + text.line(last).byte_len()
        } else {
            text.byte_len()
        };
        let before = text.byte_slice(from..edit.range.start).to_string();
        let after = text.byte_slice(edit.range.end..to).to_string();
        let old = text.byte_slice(from..to).to_string();
        let new = format!("{before}{}{after}", edit.text);
        let mut removed: Vec<&str> = old.split('\n').collect();
        let mut added: Vec<&str> = new.split('\n').collect();
        let same_start = removed
            .iter()
            .zip(&added)
            .take_while(|(old, new)| old == new)
            .count();
        removed.drain(..same_start);
        added.drain(..same_start);
        let same_end = removed
            .iter()
            .rev()
            .zip(added.iter().rev())
            .take_while(|(old, new)| old == new)
            .count();
        removed.truncate(removed.len() - same_end);
        added.truncate(added.len() - same_end);
        Self {
            line: first + 1 + same_start,
            removed: removed.into_iter().map(Into::into).collect(),
            added: added.into_iter().map(Into::into).collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty()
    }

    fn len(&self) -> usize {
        self.removed.len() + self.added.len()
    }

    /// Writes the hunk to `out`, at most `room` of its lines, and returns how many of them there
    /// are.
    fn write(&self, room: usize, out: &mut String) -> usize {
        write!(out, "@@ line {}", self.line).expect("writing to a string can't fail");
        let lines = self
            .removed
            .iter()
            .map(|line| ('-', &**line))
            .chain(self.added.iter().map(|line| ('+', &**line)));
        for (sign, line) in lines.take(room) {
            out.push('\n');
            out.push(sign);
            out.push_str(line);
        }
        self.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(range: Range<usize>, text: &str) -> TextEdit {
        TextEdit {
            range,
            text: text.into(),
        }
    }

    #[test]
    fn edits_that_touch_without_overlapping_are_fine() {
        let text = Rope::from("abcdef");
        let edits = [edit(0..2, "x"), edit(2..2, "y"), edit(2..4, "z")];
        assert_eq!(check_edits(&edits, &text), None);
    }

    #[test]
    fn an_edit_past_the_text_or_inside_a_character_is_refused() {
        let text = Rope::from("é");
        assert!(check_edits(&[edit(0..3, "")], &text).is_some(), "past it");
        assert!(check_edits(&[edit(1..2, "")], &text).is_some(), "inside é");
    }

    #[test]
    fn edits_over_the_same_text_are_refused() {
        let text = Rope::from("abcdef");
        let edits = [edit(0..3, "x"), edit(2..4, "y")];
        assert!(check_edits(&edits, &text).is_some());
    }

    fn preview_of(text: &str, edits: &[TextEdit]) -> String {
        let rope = Rope::from(text);
        assert_eq!(check_edits(edits, &rope), None, "the edits are valid");
        preview(edits, &rope)
    }

    #[test]
    fn a_change_inside_a_line_shows_the_line_before_and_after() {
        let shown = preview_of("let a = 1;\nlet b = 2;\n", &[edit(15..16, "x")]);
        assert_eq!(shown, "@@ line 2\n-let b = 2;\n+let x = 2;");
    }

    #[test]
    fn lines_put_in_whole_are_only_added() {
        let shown = preview_of("a\nb\n", &[edit(2..2, "use x;\n")]);
        assert_eq!(shown, "@@ line 2\n+use x;");
    }

    #[test]
    fn lines_taken_away_whole_are_only_removed() {
        let shown = preview_of("a\nb\nc\n", &[edit(2..4, "")]);
        assert_eq!(shown, "@@ line 2\n-b");
    }

    #[test]
    fn several_edits_are_listed_in_the_order_of_the_text() {
        let shown = preview_of("a\nb\nc\n", &[edit(4..5, "C"), edit(0..1, "A")]);
        assert_eq!(shown, "@@ line 1\n-a\n+A\n@@ line 3\n-c\n+C");
    }

    #[test]
    fn an_edit_that_changes_nothing_shows_nothing() {
        assert_eq!(preview_of("abc", &[edit(1..2, "b")]), "");
    }

    #[test]
    fn a_preview_of_a_huge_change_stops_and_says_how_much_more() {
        let text = "x\n".repeat(500);
        let shown = preview_of(&text, &[edit(0..text.len(), "")]);
        assert!(shown.lines().count() <= PREVIEW_LINES + 2, "it is cut");
        assert!(shown.ends_with("more lines"), "and says so");
    }
}
