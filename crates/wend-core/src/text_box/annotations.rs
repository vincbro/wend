//! What a text box is told is wrong with its text, and how it shows it: underlines and a box next
//! to the cursor.

use std::{fmt::Write, mem, ops::Range};

use crop::Rope;
use wend_term::{
    canvas::Canvas,
    frame::{Area, CellPosition},
    theme::Tag,
};
use wend_text::{
    Mode, text,
    text::{Paint, PaintSource},
};

use super::TextBox;
use crate::{
    config::{Level, Target},
    diagnostics::Severity,
    input::action::OverlayKind,
    text_box::hover_box::HoverBox,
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

/// Who shows what is said of the text at the cursor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum HoverState {
    /// Shown passively when diagnostics sit under the cursor.
    #[default]
    Passive,
    /// Suppressed because something else (such as an overlay) is where it would be.
    Off,
    /// Lent to a box of the owner's, which has the keys. The box here is not shown.
    Lent,
}

/// What came of putting together what the box next to the cursor says.
#[derive(Debug, Clone, Copy)]
enum Composed {
    /// There is nothing to say, so no box is to be shown.
    Nothing,
    /// A box filled the last time says it already.
    Unchanged,
    /// It is in `said` and `paints`, to go in an outline drawn as this.
    New(Tag),
}

/// The annotations of a text box and what is made from them.
///
/// After every public call of the text box the annotations are in the order they start.
/// `check_invariants` checks it.
///
/// The underlines are not kept here: they are handed to the text, as its layer of
/// `PaintSource::Problems`, where each stretch that several annotations cover is drawn for the
/// worst of them.
#[derive(Debug, Clone, Default)]
pub(super) struct Annotations {
    list: AnnotationList,
    /// The box next to the cursor, built the first time there is something for it.
    hover: Option<Box<HoverBox>>,
    /// The head the box was last filled for, none to fill it again.
    filled_for: Option<usize>,
    hover_state: HoverState,
    /// What the box is filled from: which annotations, their text and how each stretch of it
    /// is drawn. Kept so that their memory is reused.
    found: Vec<usize>,
    said: String,
    paints: Vec<Paint>,
    /// Scratch space for the underlines handed to the text and for making them apart, kept so
    /// that its memory is reused.
    underlines: Vec<Paint>,
    open_underlines: Vec<(usize, Tag)>,
}

impl Annotations {
    /// Drops the box, whose keys and settings are of the config it was built with.
    pub(super) fn forget_hover(&mut self) {
        self.hover = None;
        if self.hover_state == HoverState::Lent {
            self.hover_state = HoverState::Passive;
        }
        self.filled_for = None;
    }

    fn is_lent(&self) -> bool {
        self.hover_state == HoverState::Lent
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
        if let Some(hover) = &self.hover {
            hover.check_invariants();
        }
    }
}

impl TextBox {
    /// Makes `list` what is said of the text, which is of the text as it is now. What was said
    /// before is left in `list`, for its memory to be used again. The underlines are exactly what
    /// `list` says, also when it says what it did, which puts right the ones the text moved along
    /// with its edits to other bytes than the owner's ranges went to. A box that has nothing new
    /// to draw is not dirty.
    pub(crate) fn set_annotations(&mut self, list: &mut AnnotationList) {
        list.sort();
        let annotations = &mut self.annotations;
        if annotations.list.get() == list.get() {
            // The same things said again. The text moved the underlines along with its edits, as
            // the owner's own ranges moved with theirs, but not always to the same bytes (text
            // typed at the end of a range is not in it for the owner, and is for the text), so
            // what is said is what is drawn. The box is dirty only if that moved one.
            self.paint_underlines();
            self.check_invariants();
            return;
        }
        mem::swap(&mut annotations.list, list);
        self.show_annotations();
    }

    /// Takes the box next to the cursor away until it is let back.
    pub(crate) fn set_hover_off(&mut self, is_off: bool) {
        if is_off {
            self.end_hover();
            if self.annotations.hover_state != HoverState::Off {
                self.text.mark_dirty();
            }
            self.annotations.hover_state = HoverState::Off;
        } else if self.annotations.hover_state == HoverState::Off {
            self.text.mark_dirty();
            self.annotations.hover_state = HoverState::Passive;
        }
    }

    /// Fills `into` with what is under the cursor, or with nothing there what is on its line, for
    /// the owner to show as a box that has the keys. Returns whether there was anything to show.
    /// Until `end_hover`, no box is shown here.
    pub(crate) fn lend_hover(&mut self, into: &mut HoverBox) -> bool {
        self.annotations.hover_state = HoverState::Lent;
        self.annotations.filled_for = None;
        self.text.mark_dirty();
        let is_lent = self.refresh_hover(into);
        if is_lent {
            into.set_focused(true);
        }
        self.check_invariants();
        is_lent
    }

    /// Brings `into`, which `lend_hover` filled, up to date. Returns false when it is no longer
    /// to be shown: there is nothing left to say, or the loan was ended by something that was
    /// meant for the text.
    pub(crate) fn refresh_hover(&mut self, into: &mut HoverBox) -> bool {
        if !self.annotations.is_lent() {
            return false;
        }
        match self.compose_hover() {
            Composed::Nothing => {
                self.end_hover();
                false
            }
            Composed::Unchanged => true,
            Composed::New(outline) => {
                into.set(&self.annotations.said, &self.annotations.paints, outline);
                true
            }
        }
    }

    /// Ends the loan of what the box says, if there is one, so the box is shown here again.
    pub(crate) fn end_hover(&mut self) {
        if !self.annotations.is_lent() {
            return;
        }
        self.annotations.hover_state = HoverState::Passive;
        self.annotations.filled_for = None;
        self.text.mark_dirty();
    }

    /// Makes the underlines from the annotations again, for ones that changed or a config that
    /// did. They are handed to the text, which draws them.
    pub(super) fn show_annotations(&mut self) {
        self.paint_underlines();
        self.annotations.filled_for = None;
        self.text.mark_dirty();
        self.check_invariants();
    }

    /// Gives the text the underlines the annotations ask for, each at least a byte wide, as the
    /// text it is told of is now. The text keeps them where their bytes are through its edits,
    /// but forgets them when its text is replaced, which is why what replaces it calls this.
    pub(super) fn paint_underlines(&mut self) {
        let Annotations {
            list,
            underlines,
            open_underlines,
            ..
        } = &mut self.annotations;
        let underline = self.config.diagnostics.underline;
        // The list is in the order the annotations start, which is the order the paints need
        let paints = list
            .get()
            .iter()
            .filter(|item| underline.shows(item.severity))
            .map(|item| Paint {
                range: item.range.start..item.range.end.max(item.range.start + 1),
                tag: item.severity.tag(),
            });
        text::flatten_worst(paints, underlines, open_underlines);
        self.text.set_paints(PaintSource::Problems, underlines);
    }

    /// Gives the text the underlines again if its text was replaced since the buffer had
    /// `version`, which is when it forgot them, see `Text::forget_paints_if_replaced`.
    pub(super) fn paint_underlines_if_replaced(&mut self, version: u64) {
        if self.text.buffer().version() != version {
            self.paint_underlines();
        }
    }

    /// Fills the box next to the cursor for where the head is. Returns whether it is shown.
    fn fill_hover(&mut self) -> bool {
        let outline = match self.compose_hover() {
            Composed::Nothing => return false,
            Composed::Unchanged => return true,
            Composed::New(outline) => outline,
        };
        if self.annotations.hover.is_none() {
            // The config was checked when it was set, and that built the keys of this target too
            let target = Target::Overlay(OverlayKind::Diagnostics);
            self.annotations.hover = HoverBox::new(&self.config, target).ok().map(Box::new);
        }
        let Annotations {
            hover: Some(hover),
            said,
            paints,
            ..
        } = &mut self.annotations
        else {
            return false;
        };
        hover.set(said, paints, outline);
        true
    }

    /// Puts together what a box says of where the head is, unless the box filled last says it.
    fn compose_hover(&mut self) -> Composed {
        let head = self.text.selection().head();
        let is_lent = self.annotations.is_lent();
        // Asked for, it is shown even when the config has it never come up on its own
        let level = if is_lent {
            Level::Hint
        } else {
            self.config.diagnostics.hover
        };
        if self.annotations.hover_state == HoverState::Off
            || (self.text.mode() == Mode::Insert && !is_lent)
        {
            return Composed::Nothing;
        }
        let show_source = self.config.diagnostics.show_source;
        let rope = self.text.buffer().rope();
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
        let is_shown = is_under || (is_lent && items.iter().any(|item| on_line(&item)));
        if !is_shown {
            return Composed::Nothing;
        }
        if self.annotations.filled_for == Some(head) {
            return Composed::Unchanged;
        }
        let Annotations {
            list,
            filled_for,
            found,
            said,
            paints,
            ..
        } = &mut self.annotations;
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
        paints.clear();
        for item in found.iter().map(|&at| &items[at]) {
            if !said.is_empty() {
                said.push('\n');
            }
            let start = said.len();
            said.push_str(&item.message);
            if show_source {
                write_source(said, &item.source);
            }
            // A message of nothing has nothing to paint, but it still says how bad it is
            if said.len() > start {
                paints.push(Paint {
                    range: start..said.len(),
                    tag: hover_content(item.severity),
                });
            }
        }
        let outline = found
            .first()
            .map_or(Tag::Border, |&at| hover_content(items[at].severity));
        *filled_for = Some(head);
        Composed::New(outline)
    }

    /// Writes the box next to the cursor, which is at `cursor`. A frozen box has no cursor, so
    /// `cursor` is none for it.
    pub(super) fn render_annotations(
        &mut self,
        cursor: Option<CellPosition>,
        canvas: &mut Canvas<'_>,
    ) {
        // Most boxes are never told anything, and are drawn every frame
        if self.annotations.list.get().is_empty() {
            return;
        }
        let is_hovering = !self.annotations.is_lent() && self.fill_hover();
        if let (true, Some(cursor)) = (is_hovering, cursor) {
            self.render_hover(cursor, canvas);
        }
    }

    /// Writes the box next to the cursor, which is at `cursor`, if there is one to show.
    fn render_hover(&mut self, cursor: CellPosition, canvas: &mut Canvas<'_>) {
        let most = Area::new(self.config.hover.max_width, self.config.hover.max_height);
        let rect = self.text.rect();
        if let Some(hover) = self.annotations.hover.as_deref_mut() {
            hover.render_at(cursor, rect, most, canvas);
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

fn hover_content(severity: Severity) -> Tag {
    match severity {
        Severity::Error => Tag::HoverError,
        Severity::Warning => Tag::HoverWarning,
        Severity::Information => Tag::HoverInformation,
        Severity::Hint => Tag::HoverHint,
    }
}

#[cfg(test)]
mod tests {
    use wend_term::{canvas::Element, frame::Frame, theme::Theme};
    use wend_text::{
        TextAction, buffer,
        buffer::Buffer,
        text,
        text::{Direction, Motion, testing},
    };

    use super::*;
    use crate::{
        config::Config,
        input::{
            action::TextBoxAction,
            key::{Key, KeyCode},
        },
        probe, text_box,
        text_box::{TextBox, tests},
    };

    #[test]
    fn what_is_lent_is_taken_back_by_an_action_on_the_text() {
        let mut text_box = tests::text_box("abc def\nx", 30, 8);
        let mut list = AnnotationList::default();
        list.add(4..7, Severity::Error).message.push_str("bad");
        text_box.set_annotations(&mut list);
        let target = Target::Overlay(OverlayKind::Diagnostics);
        let mut hover = HoverBox::new(&Config::default(), target).unwrap();

        assert!(
            text_box.lend_hover(&mut hover),
            "the line has one, away from the cursor"
        );
        assert!(text_box.refresh_hover(&mut hover));

        text_box.perform(TextBoxAction::Text(TextAction::Motion(Motion::Vertical(
            Direction::Forward,
        ))));
        assert!(!text_box.refresh_hover(&mut hover));
        assert!(!text_box.lend_hover(&mut hover), "nothing on this line");
    }

    /// A box of `lines` lines `l0`, `l1` and so on, `rows` tall, with an error on the last one.
    fn box_with_an_error_on_the_last_line(lines: usize, rows: u16) -> TextBox {
        let mut text_box = tests::text_box(&"l0\n".repeat(lines - 1), 20, rows);
        let at = text_box.text().buffer().rope().byte_len();
        let mut list = AnnotationList::default();
        list.add(at..at, Severity::Error).message.push_str("bad");
        text_box.set_annotations(&mut list);
        text_box
    }

    /// What each of the first `cols` cells of the first row of `text_box` is underlined as.
    fn underlines(text_box: &mut TextBox, cols: u16) -> Vec<Option<Severity>> {
        let frame = tests::rendered(text_box);
        (0..cols)
            .map(|col| probe::diagnostic(frame.get(CellPosition::new(col, 0))))
            .collect()
    }

    #[test]
    fn the_underlines_are_the_problems_of_the_text_apart_and_never_empty() {
        let mut text_box = tests::text_box("abcdef", 20, 2);
        let mut list = AnnotationList::default();
        list.add(4..6, Severity::Warning);
        list.add(1..1, Severity::Error);
        list.add(1..3, Severity::Hint);

        text_box.set_annotations(&mut list);

        assert_eq!(
            testing::paints_of(text_box.text(), PaintSource::Problems),
            [
                Paint {
                    range: 1..2,
                    tag: Tag::DiagnosticError
                },
                Paint {
                    range: 2..3,
                    tag: Tag::DiagnosticHint
                },
                Paint {
                    range: 4..6,
                    tag: Tag::DiagnosticWarning
                }
            ],
            "in the order they start, the empty one a byte wide, the worst where two overlap"
        );
        let error = Some(Severity::Error);
        let hint = Some(Severity::Hint);
        let warning = Some(Severity::Warning);
        assert_eq!(
            underlines(&mut text_box, 7),
            [None, error, hint, None, warning, warning, None],
            "the worst of those that start together"
        );
    }

    #[test]
    fn where_underlines_overlap_the_worst_severity_wins() {
        let mut text_box = tests::text_box("abcdefgh", 20, 2);
        let mut list = AnnotationList::default();
        list.add(0..4, Severity::Warning);
        list.add(2..8, Severity::Hint);
        list.add(3..5, Severity::Error);

        text_box.set_annotations(&mut list);

        let (error, warning, hint) = (
            Some(Severity::Error),
            Some(Severity::Warning),
            Some(Severity::Hint),
        );
        assert_eq!(
            underlines(&mut text_box, 9),
            [
                warning, warning, warning, error, error, hint, hint, hint, None
            ]
        );
    }

    #[test]
    fn the_underlines_follow_the_text_when_it_is_typed_in() {
        let mut text_box = tests::text_box("abcdef", 20, 2);
        let mut list = AnnotationList::default();
        list.add(2..4, Severity::Error);
        text_box.set_annotations(&mut list);
        text_box.perform(TextBoxAction::Text(TextAction::Insert('x')));

        let error = Some(Severity::Error);
        assert_eq!(
            underlines(&mut text_box, 8),
            [None, None, None, error, error, None, None, None],
            "the cursor was at the start, so the underline moved with its bytes"
        );
    }

    /// Says that there is an error over `range` of the text, as the editor does when the
    /// diagnostics it holds changed: whatever was said before is said again.
    fn say(text_box: &mut TextBox, range: Range<usize>) {
        let mut list = AnnotationList::default();
        list.add(range, Severity::Error);
        text_box.set_annotations(&mut list);
    }

    fn move_right(text_box: &mut TextBox, times: usize) {
        for _ in 0..times {
            text_box.perform(TextBoxAction::Text(TextAction::Motion(Motion::Horizontal(
                Direction::Forward,
            ))));
        }
    }

    #[test]
    fn text_typed_at_the_end_of_an_underline_is_not_in_it_once_the_owner_says_it_again() {
        let mut text_box = tests::text_box("abcdef", 20, 2);
        say(&mut text_box, 2..4);
        move_right(&mut text_box, 4);
        text_box.perform(TextBoxAction::Text(TextAction::Insert('x')));
        // What the diagnostics hold follows an edit so that typing at the end of a range leaves
        // it where it is, and that is what the editor says
        say(&mut text_box, 2..4);

        let error = Some(Severity::Error);
        assert_eq!(
            underlines(&mut text_box, 8),
            [None, None, error, error, None, None, None, None],
            "the x is after the underline"
        );
    }

    #[test]
    fn text_typed_over_what_follows_an_underline_is_not_in_it_once_the_owner_says_it_again() {
        let mut text_box = tests::text_box("abcdefghij", 20, 2);
        say(&mut text_box, 3..6);
        text_box.text_mut().select_range(&(6..8));
        text_box.perform(TextBoxAction::Text(TextAction::DeleteSelection));
        text_box.perform(TextBoxAction::Text(TextAction::Insert('x')));
        text_box.perform(TextBoxAction::Text(TextAction::Insert('y')));
        assert_eq!(text_box.text().buffer().rope().to_string(), "abcdefxyij");
        // The text takes what replaces what is right after a range, and the diagnostics don't
        say(&mut text_box, 3..6);

        let error = Some(Severity::Error);
        assert_eq!(
            underlines(&mut text_box, 8),
            [None, None, None, error, error, error, None, None]
        );
    }

    #[test]
    fn what_the_owner_says_again_is_underlined_as_it_says_and_leaves_the_box_as_drawn() {
        let mut text_box = tests::text_box("abcdef", 20, 2);
        say(&mut text_box, 2..4);
        move_right(&mut text_box, 4);
        text_box.perform(TextBoxAction::Text(TextAction::Insert('x')));
        drop(tests::rendered(&mut text_box));

        say(&mut text_box, 2..4);

        assert!(
            text_box.is_dirty(),
            "the underline was not where it was said to be, so it is drawn again"
        );
        drop(tests::rendered(&mut text_box));
        say(&mut text_box, 2..4);
        assert!(!text_box.is_dirty(), "and when it was, it is not");
    }

    /// A box that says `2..4` of `abcdef` and has text typed at the end of that, so the
    /// underlines the text has are `2..5` and the list says `2..4`.
    fn box_that_has_typed_text_in_its_underline() -> TextBox {
        let mut text_box = tests::text_box("abcdef", 20, 2);
        say(&mut text_box, 2..4);
        move_right(&mut text_box, 4);
        text_box.perform(TextBoxAction::Text(TextAction::Insert('x')));
        text_box
    }

    #[test]
    fn an_update_with_the_text_the_box_has_keeps_the_underlines_the_text_follows() {
        let mut text_box = box_that_has_typed_text_in_its_underline();
        let before = testing::paints_of(text_box.text(), PaintSource::Problems).to_vec();
        assert_eq!(before[0].range, 2..5, "the text follows its edits");

        text_box.update(b"abcdef").unwrap();

        assert_eq!(
            testing::paints_of(text_box.text(), PaintSource::Problems),
            before
        );
    }

    #[test]
    fn an_update_of_a_box_with_unsaved_edits_keeps_the_underlines_the_text_follows() {
        let mut text_box = box_that_has_typed_text_in_its_underline();
        let before = testing::paints_of(text_box.text(), PaintSource::Problems).to_vec();

        text_box.update(b"another file").unwrap();

        assert_eq!(
            text_box.text().buffer().rope().to_string(),
            "abcdxef",
            "the text is the one that was typed"
        );
        assert_eq!(
            testing::paints_of(text_box.text(), PaintSource::Problems),
            before
        );
    }

    #[test]
    fn an_update_that_fails_keeps_the_underlines_the_text_follows() {
        let mut text_box = box_that_has_typed_text_in_its_underline();
        let before = testing::paints_of(text_box.text(), PaintSource::Problems).to_vec();

        let result = text_box.update(b"caf\xe9");

        assert!(
            matches!(
                result,
                Err(text_box::Error::Text(text::Error::Buffer(
                    buffer::Error::InvalidUtf8
                )))
            ),
            "the bytes are not UTF-8, got {result:?}"
        );
        assert_eq!(
            testing::paints_of(text_box.text(), PaintSource::Problems),
            before
        );
    }

    #[test]
    fn a_revert_of_edits_that_left_the_text_as_it_was_keeps_the_underlines_the_text_follows() {
        let mut text_box = tests::text_box("abcdef", 20, 2);
        say(&mut text_box, 2..4);
        // Everything but the first letter is taken away and typed again, so the text is the clean
        // one and what was underlined in it is gone
        text_box.text_mut().select_range(&(1..6));
        text_box.perform(TextBoxAction::Text(TextAction::DeleteSelection));
        for letter in "bcdef".chars() {
            text_box.perform(TextBoxAction::Text(TextAction::Insert(letter)));
        }
        assert_eq!(text_box.text().buffer().rope().to_string(), "abcdef");
        assert!(text_box.text().buffer().is_dirty());
        let before = testing::paints_of(text_box.text(), PaintSource::Problems).to_vec();
        assert_eq!(before, [], "the text forgets what was deleted with it");

        text_box.perform(TextBoxAction::Text(TextAction::Revert));

        assert_eq!(
            testing::paints_of(text_box.text(), PaintSource::Problems),
            before
        );
    }

    #[test]
    fn a_new_buffer_a_new_file_and_a_revert_keep_the_underlines_of_what_is_said() {
        let mut list = AnnotationList::default();
        list.add(1..3, Severity::Warning);
        let warning = Some(Severity::Warning);
        let expected = [None, warning, warning, None];

        let mut opened = tests::text_box("abcd", 20, 2);
        opened.set_annotations(&mut list);
        opened.open_buffer(Buffer::from("wxyz"));
        assert_eq!(underlines(&mut opened, 4), expected, "a new buffer");

        let mut updated = tests::text_box("abcd", 20, 2);
        let mut list = AnnotationList::default();
        list.add(1..3, Severity::Warning);
        updated.set_annotations(&mut list);
        updated.update(b"wxyz").unwrap();
        assert_eq!(underlines(&mut updated, 4), expected, "a new file");

        let mut reverted = tests::text_box("abcd", 20, 2);
        let mut list = AnnotationList::default();
        list.add(1..3, Severity::Warning);
        reverted.set_annotations(&mut list);
        reverted.perform(TextBoxAction::Text(TextAction::Insert('x')));
        reverted.perform(TextBoxAction::Text(TextAction::Revert));
        assert_eq!(underlines(&mut reverted, 4), expected, "a revert");
    }

    #[test]
    fn the_same_annotations_again_leave_the_box_as_drawn() {
        let mut text_box = box_with_an_error_on_the_last_line(3, 6);
        drop(tests::rendered(&mut text_box));
        let mut again = AnnotationList::default();
        let at = text_box.text().buffer().rope().byte_len();
        again.add(at..at, Severity::Error).message.push_str("bad");

        text_box.set_annotations(&mut again);

        assert!(
            !text_box.is_dirty(),
            "nothing changed, so nothing is drawn again"
        );
    }

    #[test]
    fn a_new_config_changes_what_is_underlined() {
        let mut text_box = tests::text_box("abc\nxyz", 20, 3);
        let mut list = AnnotationList::default();
        list.add(0..2, Severity::Error).message.push_str("bad");
        text_box.set_annotations(&mut list);
        let is_underlined = |text_box: &mut TextBox| {
            let frame = tests::rendered(text_box);
            probe::diagnostic(frame.get(CellPosition::new(0, 0))).is_some()
        };
        assert!(is_underlined(&mut text_box), "by default");

        let mut config = Config::default();
        config.diagnostics.underline = Level::Off;
        text_box.set_config(&config).unwrap();
        assert!(!is_underlined(&mut text_box), "no underline");
    }

    #[test]
    fn a_new_buffer_and_a_new_config_take_back_what_is_lent() {
        let mut text_box = tests::text_box("abc def\nx", 30, 8);
        let mut list = AnnotationList::default();
        list.add(4..7, Severity::Error).message.push_str("bad");
        text_box.set_annotations(&mut list);
        let target = Target::Overlay(OverlayKind::Diagnostics);
        let mut hover = HoverBox::new(&Config::default(), target).unwrap();

        assert!(text_box.lend_hover(&mut hover));
        text_box.open_buffer(Buffer::from("abc def\nx"));
        assert!(
            !text_box.refresh_hover(&mut hover),
            "a new buffer ends the loan"
        );

        assert!(text_box.lend_hover(&mut hover));
        text_box.set_config(&Config::default()).unwrap();
        assert!(
            !text_box.refresh_hover(&mut hover),
            "a new config ends it too"
        );
    }

    /// A box with an error under the cursor on its first line, and its lent hover box.
    fn lent_box() -> (TextBox, HoverBox) {
        let mut text_box = tests::text_box("abc def\nx", 30, 8);
        let mut list = AnnotationList::default();
        list.add(0..3, Severity::Error).message.push_str("bad");
        text_box.set_annotations(&mut list);
        let target = Target::Overlay(OverlayKind::Diagnostics);
        let mut hover = HoverBox::new(&Config::default(), target).unwrap();
        assert!(
            text_box.lend_hover(&mut hover),
            "something is under the cursor"
        );
        (text_box, hover)
    }

    #[test]
    fn a_match_a_find_and_a_key_take_back_what_is_lent() {
        let (mut text_box, mut hover) = lent_box();
        text_box.perform(TextBoxAction::Match(Direction::Forward));
        assert!(!text_box.refresh_hover(&mut hover), "a match action");

        let (mut text_box, mut hover) = lent_box();
        text_box.perform(TextBoxAction::Find);
        assert!(!text_box.refresh_hover(&mut hover), "a find action");

        let (mut text_box, mut hover) = lent_box();
        let mut requests = vec![];
        text_box.key_press(Key::new(KeyCode::Char('j')), &mut requests);
        assert!(
            !text_box.refresh_hover(&mut hover),
            "a key that moves the cursor"
        );
    }

    #[test]
    fn a_frozen_box_ignores_actions_and_keeps_what_is_lent() {
        let (mut text_box, mut hover) = lent_box();
        text_box.set_frozen(true);

        text_box.perform(TextBoxAction::Text(TextAction::Motion(Motion::Vertical(
            Direction::Forward,
        ))));

        assert!(
            text_box.refresh_hover(&mut hover),
            "nothing was done to the text"
        );
    }

    #[test]
    fn a_frozen_box_has_no_cursor_and_no_box_next_to_it() {
        let mut text_box = tests::text_box("abc\nxyz", 20, 4);
        let mut list = AnnotationList::default();
        list.add(0..2, Severity::Error).message.push_str("bad");
        text_box.set_annotations(&mut list);
        let has_box = |frame: &Frame| {
            frame
                .iter()
                .any(|(_, cell)| cell.grapheme.as_str_sanitize() == "╭")
        };
        assert!(
            has_box(&tests::rendered(&mut text_box)),
            "the error is under the cursor"
        );

        text_box.set_frozen(true);
        let frame = tests::rendered(&mut text_box);

        assert_eq!(frame.cursor(), None, "a frozen box has no cursor");
        assert!(!has_box(&frame), "and no box next to it");
    }

    #[test]
    fn a_hover_that_is_taken_away_is_not_shown_until_it_is_let_back() {
        let mut text_box = tests::text_box("abc def\nx", 30, 8);
        let mut list = AnnotationList::default();
        list.add(0..3, Severity::Error).message.push_str("bad");
        text_box.set_annotations(&mut list);
        let shows_box = |text_box: &mut TextBox| {
            let frame = tests::rendered(text_box);
            frame
                .iter()
                .any(|(_, cell)| cell.grapheme.as_str_sanitize() == "╭")
        };
        assert!(shows_box(&mut text_box), "under the cursor");

        text_box.set_hover_off(true);
        assert!(!shows_box(&mut text_box), "taken away");

        text_box.set_hover_off(false);
        assert!(shows_box(&mut text_box), "let back");
    }

    #[test]
    fn the_prompt_is_drawn_over_the_underlines() {
        let mut text_box = tests::text_box("l0\nl0\nl0\nl0\nl0\nl0", 20, 6);
        let mut list = AnnotationList::default();
        list.add(15..17, Severity::Error).message.push_str("bad");
        text_box.set_annotations(&mut list);
        text_box.set_searchable(true);
        let is_underlined = |cell: &_| probe::diagnostic(cell).is_some();
        let frame = tests::rendered(&mut text_box);
        assert!(
            frame.row(5).iter().any(is_underlined),
            "the underline is on the last row"
        );

        text_box.perform(TextBoxAction::Find);
        let prompt = text_box.prompt_rect().unwrap();
        let frame = tests::rendered(&mut text_box);

        assert_eq!(
            prompt.row + prompt.area.rows,
            6,
            "the prompt is along the bottom"
        );
        assert!(
            !frame.row(5).iter().any(is_underlined),
            "what the text box draws is under what the prompt draws over it"
        );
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
            let rect = text_box.text().rect();
            text_box.render(rect, &mut Canvas::root(&mut frame, &Theme::PLAIN));
            frame
        };

        let away = screen(&mut text_box);
        text_box.perform(TextBoxAction::Text(TextAction::Motion(Motion::Vertical(
            Direction::Forward,
        ))));
        let hovering = screen(&mut text_box);

        let drawn = |frame: &Frame, wanted: &str| {
            frame
                .iter()
                .filter(|(_, cell)| cell.grapheme.as_str_sanitize() == wanted)
                .map(|(at, _)| at)
                .collect::<Vec<_>>()
        };
        assert!(drawn(&away, "╭").is_empty(), "no box away from it");
        assert!(!drawn(&hovering, "╭").is_empty(), "a box on it");
        for corner in ["╭", "╮", "╰", "╯"] {
            for at in drawn(&hovering, corner) {
                assert!(at.col < 20 && at.row < 6, "{corner} at {at:?}");
            }
        }
    }
}
