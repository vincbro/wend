//! What a text box is told is wrong with its text, and how it shows it: underlines, a line of
//! text after each line, and a box next to the cursor.

use std::{fmt::Write, mem, ops::Range};

use crop::Rope;
use wend_term::number;

use super::{TextBox, hover_box::HoverBox};
use crate::{
    config::{Level, Target},
    diagnostics::Severity,
    frame::{Area, CellPosition, Content, Look, Rect},
    input::{
        Mode,
        action::{Action, EditorAction, OverlayKind},
        key::Key,
    },
    layout::{Canvas, text},
};

/// One thing to say of a stretch of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Annotation {
    /// The bytes it is of.
    pub(crate) range: Range<usize>,
    pub(crate) severity: Severity,
    pub(crate) message: String,
    /// Who found it and its code, empty when neither is known.
    pub(crate) source: String,
}

/// A list of annotations that keeps the memory of the ones it held, so one that is filled
/// again after every edit allocates nothing.
#[derive(Debug, Clone, Default)]
pub(crate) struct AnnotationList {
    /// The first `len` are the list, the rest are only memory.
    items: Vec<Annotation>,
    len: usize,
}

impl AnnotationList {
    pub(crate) fn clear(&mut self) {
        self.len = 0;
    }

    /// Adds an annotation of `range` with its texts empty, and returns it to write them.
    pub(crate) fn add(&mut self, range: Range<usize>, severity: Severity) -> &mut Annotation {
        if self.len == self.items.len() {
            self.items.push(Annotation {
                range: 0..0,
                severity,
                message: String::new(),
                source: String::new(),
            });
        }
        let item = &mut self.items[self.len];
        self.len += 1;
        item.range = range;
        item.severity = severity;
        item.message.clear();
        item.source.clear();
        item
    }

    fn get(&self) -> &[Annotation] {
        &self.items[..self.len]
    }

    /// Puts them in the order they start, the worst first of those that start together.
    fn sort(&mut self) {
        self.items[..self.len].sort_by_key(|item| (item.range.start, rank(item.severity)));
    }
}

/// What is written after the end of a line.
#[derive(Debug, Clone)]
struct Note {
    line: usize,
    severity: Severity,
    text: String,
}

/// Whether the hover box next to the cursor is passive, suppressed, or focused.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum HoverState {
    /// Shown passively when diagnostics sit under the cursor.
    #[default]
    Passive,
    /// Suppressed because something else (such as an overlay) is where it would be.
    Off,
    /// Shown and receiving key presses.
    Focused,
}

/// The annotations of a text box and what is made from them.
///
/// After every public call of the text box the annotations are in the order they start, and the
/// first `noted` notes are one to a line in the order of the lines. `check_invariants` checks
/// them.
#[derive(Debug, Clone, Default)]
pub(super) struct Annotations {
    list: AnnotationList,
    /// The first `noted` are the notes, the rest are only memory.
    notes: Vec<Note>,
    noted: usize,
    /// The box next to the cursor, built the first time there is something for it.
    hover: Option<Box<HoverBox>>,
    /// The head the box was last filled for, none to fill it again.
    filled_for: Option<usize>,
    /// Whether the hover box is passive, suppressed, or focused.
    hover_state: HoverState,
    /// The columns past the right of the text box that a note may run into.
    spill: u16,
    /// What the box is filled from: which annotations, their text and how each stretch of it
    /// is drawn. Kept so that their memory is reused.
    found: Vec<usize>,
    said: String,
    tints: Vec<(Range<usize>, Content)>,
}

impl Annotations {
    /// Drops the box, whose keys and settings are of the config it was built with.
    pub(super) fn forget_hover(&mut self) {
        self.hover = None;
        if self.hover_state == HoverState::Focused {
            self.hover_state = HoverState::Passive;
        }
        self.filled_for = None;
    }

    pub(super) fn is_focused(&self) -> bool {
        self.hover_state == HoverState::Focused
    }

    /// Whether what the focused box shows changed since it was drawn.
    pub(super) fn is_dirty(&self) -> bool {
        self.is_focused() && self.hover.as_ref().is_some_and(|hover| hover.is_dirty())
    }

    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            self.list
                .get()
                .is_sorted_by_key(|item| (item.range.start, rank(item.severity))),
            "set_annotations sorts them"
        );
        assert!(
            self.notes[..self.noted].is_sorted_by(|left, right| left.line < right.line),
            "a line has one note, made in the order of the lines"
        );
        assert!(
            !self.is_focused() || self.hover.is_some(),
            "only a box that is there is given the keys"
        );
        if let Some(hover) = &self.hover {
            hover.check_invariants();
        }
    }
}

impl TextBox {
    /// Makes `list` what is said of the text, which is of the text as it is now. What was said
    /// before is left in `list`, for its memory to be used again.
    pub(crate) fn set_annotations(&mut self, list: &mut AnnotationList) {
        list.sort();
        let annotations = &mut self.annotations;
        if annotations.list.get() == list.get() {
            return;
        }
        mem::swap(&mut annotations.list, list);
        self.show_annotations();
    }

    /// Takes the box next to the cursor away until it is let back.
    pub(crate) fn set_hover_off(&mut self, is_off: bool) {
        if is_off {
            self.unfocus_hover();
            self.is_dirty |= self.annotations.hover_state != HoverState::Off;
            self.annotations.hover_state = HoverState::Off;
        } else if self.annotations.hover_state == HoverState::Off {
            self.is_dirty = true;
            self.annotations.hover_state = HoverState::Passive;
        }
    }

    /// Gives the keys to the box next to the cursor, which shows what is under the cursor, or
    /// with nothing there what is on its line. Returns whether there was anything to show.
    pub(crate) fn focus_hover(&mut self) -> bool {
        self.annotations.hover_state = HoverState::Focused;
        self.annotations.filled_for = None;
        self.is_dirty = true;
        let is_shown = self.fill_hover();
        match &mut self.annotations.hover {
            Some(hover) if is_shown => hover.set_focused(true),
            _ => self.annotations.hover_state = HoverState::Passive,
        }
        self.check_invariants();
        self.annotations.is_focused()
    }

    /// Takes the keys back from the box, if it has them.
    pub(super) fn unfocus_hover(&mut self) {
        if !self.annotations.is_focused() {
            return;
        }
        self.annotations.hover_state = HoverState::Passive;
        self.annotations.filled_for = None;
        self.is_dirty = true;
        if let Some(hover) = &mut self.annotations.hover {
            hover.set_focused(false);
        }
    }

    /// Feeds `key` to the focused box. Closing it takes the keys back, and what neither does
    /// is added to `requests`, which this clears first.
    pub(super) fn hover_key_press(&mut self, key: Key, requests: &mut Vec<Action>) {
        let Some(hover) = &mut self.annotations.hover else {
            return;
        };
        hover.key_press(key, requests);
        let close = Action::Editor(EditorAction::CloseOverlay);
        let is_closed = requests.contains(&close);
        // The keys are those of the window of diagnostics, whose pick has nothing to pick here
        requests.retain(|action| *action != close && !matches!(action, Action::Overlay(_)));
        if is_closed {
            self.unfocus_hover();
        }
    }

    /// Lets the text written after a line run `cols` past the right of the text box.
    pub(crate) fn set_note_spill(&mut self, cols: u16) {
        self.is_dirty |= self.annotations.spill != cols;
        self.annotations.spill = cols;
    }

    /// Makes the underlines and the notes from the annotations again, for ones that changed or
    /// a config that did.
    pub(super) fn show_annotations(&mut self) {
        let underline = self.config.diagnostics.underline;
        let marks = self.annotations.list.get().iter();
        let marks = marks
            .filter(|item| underline.shows(item.severity))
            .map(|item| (item.range.start..item.range.end, item.severity));
        self.next_marks.clear();
        self.next_marks.extend(
            marks.map(|(range, severity)| (range.start..range.end.max(range.start + 1), severity)),
        );
        self.next_marks
            .sort_unstable_by_key(|(range, severity)| (range.start, range.end, *severity));
        mem::swap(&mut self.marks, &mut self.next_marks);

        let settings = &self.config.diagnostics;
        let rope = self.buffer.rope();
        let Annotations {
            list, notes, noted, ..
        } = &mut self.annotations;
        let line_of = |item: &Annotation| line_of(rope, item.range.start);
        let shown = list.get();
        *noted = 0;
        let mut from = 0;
        while from < shown.len() {
            let line = line_of(&shown[from]);
            let on_line = shown[from..]
                .iter()
                .take_while(|item| line_of(item) == line)
                .count();
            let items = shown[from..from + on_line]
                .iter()
                .filter(|item| settings.inline.shows(item.severity));
            from += on_line;
            let count = items.clone().count();
            let Some(worst) = items.min_by_key(|item| rank(item.severity)) else {
                continue;
            };
            if *noted == notes.len() {
                notes.push(Note {
                    line,
                    severity: worst.severity,
                    text: String::new(),
                });
            }
            let note = &mut notes[*noted];
            *noted += 1;
            (note.line, note.severity) = (line, worst.severity);
            let text = &mut note.text;
            text.clear();
            text.push_str(&settings.marker);
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(worst.message.lines().next().unwrap_or_default());
            if settings.show_source {
                write_source(text, &worst.source);
            }
            if settings.show_count && count > 1 {
                write!(text, " (+{})", count - 1).expect("writing to a string can't fail");
            }
        }
        self.annotations.filled_for = None;
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Fills the box next to the cursor for where the head is. Returns whether it is shown.
    fn fill_hover(&mut self) -> bool {
        let head = self.selection.head();
        let is_focused = self.annotations.is_focused();
        // Asked for, it is shown even when the config has it never come up on its own
        let level = match self.config.diagnostics.hover {
            Level::Off if is_focused => Level::Hint,
            level => level,
        };
        if self.annotations.hover_state == HoverState::Off
            || (self.mode == Mode::Insert && !is_focused)
        {
            return false;
        }
        let show_source = self.config.diagnostics.show_source;
        let rope = self.buffer.rope();
        let line = line_of(rope, head);
        let under = |item: &&Annotation| {
            level.shows(item.severity)
                && (item.range.start..item.range.end.max(item.range.start + 1)).contains(&head)
        };
        let on_line = |item: &&Annotation| {
            level.shows(item.severity) && line_of(rope, item.range.start) == line
        };
        let items = self.annotations.list.get();
        let is_under = items.iter().any(|item| under(&item));
        // The line is only looked at for a box that was asked for
        let is_shown = is_under || (is_focused && items.iter().any(|item| on_line(&item)));
        if !is_shown {
            return false;
        }
        if self.annotations.filled_for == Some(head) {
            return true;
        }
        if self.annotations.hover.is_none() {
            // The config was checked when it was set, and that built the keys of this target too
            let target = Target::Overlay(OverlayKind::Diagnostics);
            self.annotations.hover = HoverBox::new(&self.config, target).ok().map(Box::new);
        }
        let Annotations {
            list,
            hover: Some(hover),
            filled_for,
            found,
            said,
            tints,
            ..
        } = &mut self.annotations
        else {
            return false;
        };
        let items = list.get();
        found.clear();
        found.extend(items.iter().enumerate().filter_map(|(at, item)| {
            let is_wanted = if is_under {
                under(&item)
            } else {
                on_line(&item)
            };
            is_wanted.then_some(at)
        }));
        // By place after severity, so those as bad as each other stay in the order they came
        found.sort_unstable_by_key(|&at| (rank(items[at].severity), at));
        said.clear();
        tints.clear();
        for item in found.iter().map(|&at| &items[at]) {
            if !said.is_empty() {
                said.push('\n');
            }
            let start = said.len();
            said.push_str(&item.message);
            if show_source {
                write_source(said, &item.source);
            }
            tints.push((start..said.len(), hover_content(item.severity)));
        }
        let outline = tints
            .first()
            .map_or(Content::Border, |&(_, content)| content);
        hover.set(said, tints, outline);
        *filled_for = Some(head);
        true
    }

    /// Writes the notes after their lines and the box next to the cursor, which is at `cursor`.
    pub(super) fn render_annotations(
        &mut self,
        cursor: Option<CellPosition>,
        canvas: &mut Canvas<'_>,
    ) {
        let is_hovering = self.fill_hover();
        // What it had the keys for is gone
        if !is_hovering {
            self.unfocus_hover();
        }
        let rect = self.rect;
        let head_line = self.buffer.rope().line_of_byte(self.selection.head());
        let room = Rect::new(
            rect.col,
            rect.row,
            Area::new(
                rect.area.cols.saturating_add(self.annotations.spill),
                rect.area.rows,
            ),
        );
        let notes = &self.annotations.notes[..self.annotations.noted];
        let gap = usize::from(self.config.diagnostics.gap.max(1));
        let mut wide = canvas.widen(self.annotations.spill);
        for (row, line, cols) in self.line_ends() {
            if is_hovering && line == head_line {
                continue;
            }
            let Ok(at) = notes.binary_search_by_key(&line, |note| note.line) else {
                continue;
            };
            let note = &notes[at];
            let style = Look {
                content: inline_content(note.severity),
                line: line == head_line,
                ..Look::default()
            };
            // The last slot of a line is for its break, where the cursor can be, so one blank
            // column at least keeps it from being covered
            let col = cols.saturating_sub(1) + gap;
            text::write(&mut wide, room, number::exact(row), col, &note.text, style);
        }
        let most = Area::new(
            self.config.diagnostics.hover_max_width,
            self.config.diagnostics.hover_max_height,
        );
        if let (true, Some(cursor), Some(hover)) =
            (is_hovering, cursor, self.annotations.hover.as_deref_mut())
        {
            hover.render(cursor, rect, most, canvas);
        }
    }
}

/// The line the byte `at` is on. An owner's ranges may be past the end or inside a character,
/// which a line lookup can't take.
fn line_of(rope: &Rope, at: usize) -> usize {
    let mut at = at.min(rope.byte_len());
    while !rope.is_char_boundary(at) {
        at -= 1;
    }
    rope.line_of_byte(at)
}

/// Adds `source` to `out` in brackets, nothing when it is empty.
fn write_source(out: &mut String, source: &str) {
    if !source.is_empty() {
        write!(out, " ({source})").expect("writing to a string can't fail");
    }
}

/// How bad a severity is, the worst the lowest.
pub(crate) fn rank(severity: Severity) -> u8 {
    match severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Information => 2,
        Severity::Hint => 3,
    }
}

fn inline_content(severity: Severity) -> Content {
    match severity {
        Severity::Error => Content::InlineError,
        Severity::Warning => Content::InlineWarning,
        Severity::Information => Content::InlineInformation,
        Severity::Hint => Content::InlineHint,
    }
}

fn hover_content(severity: Severity) -> Content {
    match severity {
        Severity::Error => Content::HoverError,
        Severity::Warning => Content::HoverWarning,
        Severity::Information => Content::HoverInformation,
        Severity::Hint => Content::HoverHint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        frame::Frame,
        input::{action::TextBoxAction, key::KeyCode},
        layout::Element,
        text_box::{Direction, Motion, tests},
        theme::Theme,
    };

    #[test]
    fn a_focused_box_takes_the_keys_until_it_is_closed() {
        let mut text_box = tests::text_box("abc def\nx", 30, 8);
        let mut list = AnnotationList::default();
        list.add(4..7, Severity::Error).message.push_str("bad");
        text_box.set_annotations(&mut list);
        let mut requests = vec![];
        let head = text_box.selection().head();

        assert!(
            text_box.focus_hover(),
            "the line has one, away from the cursor"
        );
        text_box.key_press(Key::new(KeyCode::Char('l')), &mut requests);
        assert_eq!(text_box.selection().head(), head, "the box has the keys");

        text_box.key_press(Key::new(KeyCode::Esc), &mut requests);
        assert!(requests.is_empty(), "closing is the box's own");
        text_box.key_press(Key::new(KeyCode::Char('l')), &mut requests);
        assert_ne!(text_box.selection().head(), head, "the text has them again");

        text_box.perform(TextBoxAction::Motion(Motion::Vertical(Direction::Forward)));
        assert!(!text_box.focus_hover(), "nothing on this line");
    }

    #[test]
    fn any_text_box_shows_what_it_is_told_and_keeps_the_hover_box_inside_itself() {
        let mut text_box = tests::text_box("ab\ncd", 20, 6);
        let mut list = AnnotationList::default();
        let annotation = list.add(3..5, Severity::Error);
        annotation.message.push_str(&"long ".repeat(30));
        text_box.set_annotations(&mut list);
        let area = Area::new(40, 10);
        let screen = |text_box: &mut TextBox| {
            let mut frame = Frame::new(area, None);
            let rect = text_box.rect();
            text_box.render(rect, &mut Canvas::root(&mut frame, &Theme::PLAIN));
            frame
        };

        let noted = screen(&mut text_box);
        text_box.perform(TextBoxAction::Motion(Motion::Vertical(Direction::Forward)));
        let hovering = screen(&mut text_box);

        let drawn = |frame: &Frame, wanted: &str| {
            frame
                .iter()
                .filter(|(_, cell)| cell.grapheme.as_str_sanitize() == wanted)
                .map(|(at, _)| at)
                .collect::<Vec<_>>()
        };
        assert!(!drawn(&noted, "●").is_empty(), "the text after the line");
        assert!(drawn(&noted, "╭").is_empty(), "no box away from it");
        assert!(!drawn(&hovering, "╭").is_empty(), "a box on it");
        for corner in ["╭", "╮", "╰", "╯"] {
            for at in drawn(&hovering, corner) {
                assert!(at.col < 20 && at.row < 6, "{corner} at {at:?}");
            }
        }
    }
}
