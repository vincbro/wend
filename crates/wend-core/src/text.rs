use std::{mem, num::NonZeroUsize, ops};

use wend_term::number;

use crate::{
    buffer::{Buffer, Change, Changes},
    frame::{CellPosition, Rect},
    input::{Mode, action::TextAction},
};

mod edit;
mod error;
pub use error::{Error, Result};
mod grapheme;
mod limits;
use limits::Limits;
mod motion;
use motion::WordClass;
pub use motion::{Direction, Motion};
mod paint;
use paint::Paints;
pub use paint::{Paint, PaintSource};
pub(crate) use paint::{flatten_latest, flatten_worst};
mod render;
mod reveal;
pub(crate) use reveal::Viewpoint;
mod selection;
pub use selection::Selection;
mod viewport;
use viewport::Viewport;
mod wrap;
use wrap::{Glyph, ScrollOffset, Slot, SlotPosition, Wrap};
#[cfg(test)]
pub(crate) mod fuzz;

/// Decides what a selection change does to the column up and down aim for.
#[derive(Debug, Clone, Copy)]
enum ColumnPolicy {
    /// Keeps aiming for the same column, for moving up and down through short lines.
    Keep,
    /// Aims for the column the head is on now.
    Sync,
}

/// What a [`Text`] reads from outside to lay itself out: plain values, so the text knows nothing
/// of the editor's config. Whatever holds a text builds them from its own config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextSettings {
    /// The columns between tab stops. Never zero, a tab would have no width.
    pub tab_width: NonZeroUsize,
    /// The rows kept between the head and the top or bottom of the area while the text scrolls.
    pub scroll_margin: usize,
}

impl TextSettings {
    /// The columns to a tab that the default config has.
    const DEFAULT_TAB_WIDTH: NonZeroUsize = NonZeroUsize::new(4).expect("4 is not zero");
}

impl Default for TextSettings {
    /// Four columns to a tab and ten rows of margin, which is the default config's.
    fn default() -> Self {
        Self {
            tab_width: Self::DEFAULT_TAB_WIDTH,
            scroll_margin: 10,
        }
    }
}

/// Shows a buffer in a rectangle of the frame, with a selection, and fills all of it with text.
///
/// After every public call both ends of the selection sit on grapheme starts, the head
/// is on screen and `desired_col` is inside the width. A read-only box holds the text its owner
/// last gave it, whatever keys it was given. A growable box is scrolled to the top while all of
/// its text fits. Each layer of paints is in the order its paints start, apart, with none of
/// them empty, and it follows every edit of the text. Every change to what is drawn marks the
/// box dirty, which only drawing it, or `mark_drawn`, takes back. `check_invariants` checks them,
/// but for the last, which `Editor` checks on the frames it skips.
///
/// A text knows movement, editing and drawing and nothing else, and is told only its
/// [`TextSettings`], never the config: what is laid over it (a search and its prompt, what is
/// said to be wrong with it and the box next to the cursor) is `TextBox`'s, and asks of it only
/// what is generic here, which is to read and restore its viewpoint, the bytes in view, the rows
/// something covers and the paints to draw, which is how a search has its matches drawn and a
/// box has what is wrong with it underlined. The words of a language are one more layer, which
/// whatever holds the syntax of the text sets, and it knows nothing of the syntax.
#[derive(Debug, Clone)]
pub struct Text {
    buffer: Buffer,
    rect: Rect,
    viewport: Viewport,
    selection: Selection,
    /// How many rows at the bottom something lies over, so what is revealed is kept clear of
    /// them. Set by whoever covers them, and it doesn't change what is drawn.
    covered_rows: u16,
    /// What the text is drawn over with, a layer for each owner. They follow the edits of the
    /// text, see `edit_buffer`.
    paints: Paints,
    /// Scratch space for `word_backward`, kept so that its memory is reused.
    word_scratch: Vec<(usize, WordClass)>,
    /// Scratch space for building inserted line breaks and indentation, kept so that its memory
    /// is reused.
    edit_scratch: String,

    desired_col: usize,

    /// How many lines the text may have, and whether the user may change it. Only the owner
    /// changes a read-only box's text, with `open_buffer`, `update` and `limit_lines`.
    limits: Limits,

    mode: Mode,
    /// The line a frozen box draws as the current one, since it shows no cursor to have one.
    marked_line: Option<usize>,
    /// Whether anything that is drawn may have changed since it was.
    is_dirty: bool,
}

impl Text {
    #[must_use]
    pub fn new(rect: Rect, settings: TextSettings) -> Self {
        let buffer = Buffer::new();
        let mut text = Self {
            buffer,
            rect,
            viewport: Viewport::new(rect.area, settings),
            selection: Selection::point(0),
            covered_rows: 0,
            paints: Paints::default(),
            word_scratch: vec![],
            edit_scratch: String::new(),

            desired_col: 0,

            limits: Limits::default(),

            mode: Mode::Normal,
            marked_line: None,
            is_dirty: true,
        };
        // `resize` does nothing for the rect the text already has
        text.refresh_wrap();
        text
    }

    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.is_dirty |= self.mode != mode;
        self.mode = mode;
    }

    /// Makes the text ignore everything that would change how it is drawn, its actions for
    /// motions, scrolling, modes and edits, and draw no cursor or selection. Its owner can still
    /// change the text.
    pub fn set_frozen(&mut self, is_frozen: bool) {
        self.limits.set_frozen(is_frozen);
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Makes the box draw `line`, counted from 0, as the current one while it is frozen, for an
    /// owner that points at a line of it.
    pub(crate) fn set_marked_line(&mut self, line: Option<usize>) {
        self.is_dirty |= self.marked_line != line;
        self.marked_line = line;
    }

    /// Says the box is sized by its text, see `Element::rows`, so it stays at the top while all
    /// of the text fits.
    pub(crate) fn set_growable(&mut self) {
        self.viewport.set_growable();
        self.set_selection(self.selection, ColumnPolicy::Keep);
        self.check_invariants();
    }

    /// Does what `action` says to the text, the selection or the mode.
    pub fn perform(&mut self, action: TextAction) {
        if self.limits.is_frozen() {
            return;
        }
        self.is_dirty = true;
        match action {
            TextAction::Motion(motion) => {
                self.move_selection(motion, matches!(self.mode, Mode::Select));
            }
            TextAction::Mode(mode) => self.mode = mode,
            TextAction::CollapseSelection => self.collapse_selection(),
            TextAction::CollapseStart => self.collapse_start(),
            TextAction::CollapseEnd => self.collapse_end(),
            TextAction::Insert(c) => self.insert(c),
            // Needs the key that ran it, which only `key_press` has
            TextAction::InsertTyped => {}
            TextAction::Delete => self.delete(),
            TextAction::DeleteSelection => self.delete_selection(),
            TextAction::SelectRow => self.select_row(),
            TextAction::OpenLine => self.new_line(),
            TextAction::OpenLineAbove => self.new_line_above(),
            TextAction::Revert => self.revert(),
        }
        self.check_invariants();
    }

    /// The bytes the selection covers, the whole of its last grapheme included.
    #[must_use]
    pub(crate) fn selected_range(&self) -> ops::Range<usize> {
        self.selection_range()
    }

    #[must_use]
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    /// Takes what was saved of the text, see `Buffer::saved`.
    pub(crate) fn saved(&mut self, rope: crop::Rope) {
        self.buffer.saved(rope);
    }

    /// What happened to the text since this was last called, see `Buffer::take_changes`.
    pub fn take_changes(&mut self) -> Changes {
        self.buffer.take_changes()
    }

    /// Replaces the contents of `out` with pending changes, reusing allocations, see
    /// `Buffer::drain_changes`.
    pub(crate) fn drain_changes<'a>(&mut self, out: &'a mut Vec<Change>) -> Option<&'a [Change]> {
        self.buffer.drain_changes(out)
    }

    /// Makes the box refuse every change to its text, or accept them again. Only a change to the
    /// text is refused: the mode, the selection and every motion work as in any box, and what
    /// the owner puts in with `open_buffer` and `update` is not refused either.
    pub fn set_read_only(&mut self, read_only: bool) {
        self.limits.set_read_only(read_only, self.buffer.rope());
        self.check_invariants();
    }

    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.limits.is_read_only()
    }

    /// Takes what the owner put in as the text of a read-only box.
    fn owner_changed_text(&mut self) {
        self.limits.owner_changed_text(self.buffer.rope());
    }

    /// Limits the text to `limit` lines, from now on. What is there past it is cut off.
    pub fn limit_lines(&mut self, limit: NonZeroUsize) {
        self.limits.set_line_limit(limit);
        self.clip_to_line_limit();
        self.owner_changed_text();
        self.viewport.mark_dirty();
        self.set_selection(self.selection, ColumnPolicy::Sync);
        self.check_invariants();
    }

    /// Adds `text` at the end of the text, as the owner of a box that shows what a command
    /// prints. The selection stays where it is.
    pub fn append(&mut self, text: &str) {
        let end = self.buffer.rope().byte_len();
        self.edit_buffer(end..end, text);
        self.clip_to_line_limit();
        self.owner_changed_text();
        self.viewport.mark_dirty();
        self.set_selection(self.selection, ColumnPolicy::Keep);
        self.check_invariants();
    }

    /// Takes in the file's new contents. The selection keeps its bytes as far as the new
    /// text reaches, the same way a revert does.
    pub fn update(&mut self, bytes: &[u8]) -> Result<()> {
        let version = self.buffer.version();
        let result = self.buffer.update(bytes);
        if result.is_ok() {
            self.forget_paints_if_replaced(version);
            self.clip_to_line_limit();
            self.owner_changed_text();
            self.viewport.mark_dirty();
            self.set_selection(self.selection, ColumnPolicy::Sync);
        }
        self.check_invariants();
        Ok(result?)
    }

    /// Collapses the selection onto its head, so only the cursor is left.
    pub fn collapse_selection(&mut self) {
        self.set_selection(Selection::point(self.selection.head()), ColumnPolicy::Keep);
        self.check_invariants();
    }

    /// Drops the selection down to its first grapheme.
    pub fn collapse_start(&mut self) {
        self.set_selection(Selection::point(self.selection.start()), ColumnPolicy::Sync);
        self.check_invariants();
    }

    /// Drops the selection down to the place just after its last grapheme, so what is typed
    /// there follows the selection. A line break stays after the cursor, so a selection that
    /// ends on one collapses in front of it.
    pub fn collapse_end(&mut self) {
        let last = self.selection.end();
        let after = self.clamped_grapheme_end(last);
        let on_break = after > last && self.buffer.rope().byte(after - 1) == b'\n';
        let at = if on_break { last } else { after };
        self.set_selection(Selection::point(at), ColumnPolicy::Sync);
        self.check_invariants();
    }

    /// Selects the screen row the head is on, growing a selection that spans rows.
    pub fn select_row(&mut self) {
        let Some(pos) = self.head_position() else {
            return;
        };
        let (Some(first), Some(last)) = (
            self.viewport.wrap().edge_glyph(pos.row, Direction::Forward),
            self.viewport
                .wrap()
                .edge_glyph(pos.row, Direction::Backward),
        ) else {
            return;
        };
        let start = self.selection.start().min(first.start());
        // Ends are graphemes included, so the last glyph's start, not its end
        let end = self.selection.end().max(last.start());
        self.set_selection(Selection::new(start, end), ColumnPolicy::Sync);
        self.check_invariants();
    }

    /// The text of the line the head is in, without its line break.
    #[must_use]
    pub(crate) fn head_line_text(&self) -> String {
        let rope = self.buffer.rope();
        let line = rope.line_of_byte(self.selection.head());
        if line >= rope.line_len() {
            return String::new();
        }
        rope.line(line)
            .to_string()
            .trim_end_matches(['\r', '\n'])
            .to_owned()
    }

    /// How many graphemes of its line are before the head. Walks the line from its start, so
    /// this costs as much as the column.
    #[must_use]
    pub(crate) fn head_column(&self) -> usize {
        let rope = self.buffer.rope();
        let head = self.selection.head();
        let start = rope.byte_of_line(rope.line_of_byte(head));
        rope.byte_slice(start..head).graphemes().count()
    }

    /// Returns the selected snippet and its 1-based `(start_line, end_line)` range. When only a
    /// single grapheme is selected, falls back to the full line under the cursor.
    #[must_use]
    pub(crate) fn context_snippet(&self) -> (String, usize, usize) {
        let rope = self.buffer.rope();
        if rope.byte_len() == 0 {
            return (String::new(), 1, 1);
        }
        let start = self.selection.start().min(rope.byte_len());
        let end_start = self.selection.end().min(rope.byte_len());
        let last_len = rope
            .byte_slice(end_start..)
            .graphemes()
            .next()
            .map_or(0, |grapheme| grapheme.len());
        let end = (end_start + last_len).min(rope.byte_len());
        let start_line = rope.line_of_byte(start);
        let end_byte = end.saturating_sub(1).max(start);
        let end_line = rope.line_of_byte(end_byte);
        let snippet = if start == end_start {
            self.head_line_text()
        } else {
            rope.byte_slice(start..end).to_string()
        };
        (snippet, start_line + 1, end_line + 1)
    }

    #[must_use]
    pub(crate) fn head_line(&self) -> usize {
        let rope = self.buffer.rope();
        let line = rope.line_of_byte(self.selection.head());
        if line >= rope.line_len() {
            rope.line_len()
        } else {
            line
        }
    }

    /// Says what is drawn may have changed since it was last drawn. What lies over the text, the
    /// prompt and the annotations, calls it for its own changes, which `draw` takes back.
    pub(crate) fn mark_dirty(&mut self) {
        self.is_dirty = true;
    }

    /// Whether the box ignores everything that would change how it is drawn, see `set_frozen`.
    pub(crate) fn is_frozen(&self) -> bool {
        self.limits.is_frozen()
    }

    /// Says what it holds is up to date on screen, for the draw and for an owner that leaves it
    /// out of one.
    pub(crate) fn mark_drawn(&mut self) {
        self.is_dirty = false;
    }

    /// Returns where the head is in the frame, scrolling first so it is on screen, none if
    /// the area is empty. The area comes from the terminal, which can report no size at all.
    pub fn cursor_position(&mut self) -> Option<CellPosition> {
        self.ensure_cursor_visible();
        let pos = self.head_position()?;
        Some(Self::cell_position(self.rect, pos))
    }

    /// Returns the slot the head is in, none if it is off screen.
    fn head_position(&self) -> Option<SlotPosition> {
        self.viewport.wrap().find_byte(self.selection.head())
    }

    /// Returns where a slot of the wrap ends up in the frame.
    fn cell_position(rect: Rect, pos: SlotPosition) -> CellPosition {
        CellPosition::new(
            rect.col
                .saturating_add(number::exact::<usize, u16>(pos.col)),
            rect.row
                .saturating_add(number::exact::<usize, u16>(pos.row)),
        )
    }

    /// The only way the selection changes. Snaps both ends to graphemes, scrolls so the
    /// head is visible and updates the column up and down aim for.
    fn set_selection(&mut self, selection: Selection, policy: ColumnPolicy) {
        self.is_dirty = true;
        self.selection = Selection::new(
            self.grapheme_start(selection.anchor()),
            self.grapheme_start(selection.head()),
        );
        self.ensure_cursor_visible();
        if let ColumnPolicy::Sync = policy {
            self.sync_desired_col();
        }
    }

    /// Makes the column the head is on the one up and down aim for.
    fn sync_desired_col(&mut self) {
        if let Some(pos) = self.head_position() {
            self.desired_col = pos.col;
        }
    }

    /// The settings the text lays itself out by.
    #[must_use]
    pub fn settings(&self) -> TextSettings {
        self.viewport.settings()
    }

    /// Follows `settings` from the next frame on. Settings the text already has change nothing,
    /// and mark nothing to be drawn again.
    ///
    /// A text held by a `TextBox` is given its settings by `TextBox::set_config`, which follows
    /// the keys, the prompt and what is shown of the annotations too, which this leaves as
    /// they are.
    pub fn set_settings(&mut self, settings: TextSettings) {
        if self.viewport.settings() == settings {
            return;
        }
        self.viewport.set_settings(settings);
        self.is_dirty = true;
        self.set_selection(self.selection, ColumnPolicy::Sync);
        self.check_invariants();
    }

    /// Sets the columns between tab stops, from the next frame on.
    pub fn set_tab_width(&mut self, tab_width: NonZeroUsize) {
        self.set_settings(TextSettings {
            tab_width,
            ..self.viewport.settings()
        });
    }

    /// Moves the text box to `rect`, which changes nothing when it is already there.
    pub fn resize(&mut self, rect: Rect) {
        if self.rect == rect {
            return;
        }
        self.rect = rect;
        self.desired_col = self
            .desired_col
            .min(self.rect.area.width().saturating_sub(1));
        self.viewport.mark_dirty();
        self.set_selection(self.selection, ColumnPolicy::Keep);
        self.check_invariants();
    }

    /// Returns how many rows from the top hold text, the rest are below the end of the buffer.
    #[must_use]
    pub(crate) fn rows_with_text(&self) -> usize {
        self.viewport.wrap().last_row().map_or(0, |row| row + 1)
    }

    /// Returns the screen row the head is on and the line it is in, none if it is off screen.
    #[must_use]
    pub(crate) fn head_row_and_line(&self) -> Option<(usize, usize)> {
        let slot = self.head_position()?;
        let metadata = self.viewport.wrap().row_metadata(slot.row)?;
        Some((slot.row, metadata.line))
    }

    /// Returns the rectangle of the frame the text box is in.
    #[must_use]
    pub(crate) fn rect(&self) -> Rect {
        self.rect
    }

    /// Shows `new_buffer` from its start and returns the buffer shown until now.
    pub fn open_buffer(&mut self, mut new_buffer: Buffer) -> Buffer {
        mem::swap(&mut new_buffer, &mut self.buffer);
        self.paints.clear();
        self.clip_to_line_limit();
        self.owner_changed_text();
        // The old selection and scroll are byte and line offsets into the old buffer
        self.desired_col = 0;
        self.rebuild_at(ScrollOffset::default());
        self.set_selection(Selection::point(0), ColumnPolicy::Sync);
        self.check_invariants();
        new_buffer
    }

    /// Checks the rules every public function has to leave the text box in, and the ones of the
    /// buffer and the wraps it holds. Debug builds only.
    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.buffer.check_invariants();
        self.paints.check_invariants();
        self.limits.check_invariants(self.buffer.rope());
        self.viewport.check_invariants();

        let rope = self.buffer.rope();
        for byte in [self.selection.anchor(), self.selection.head()] {
            assert!(
                byte <= rope.byte_len() && rope.is_char_boundary(byte),
                "set_selection snaps both ends onto grapheme starts inside the rope, got {byte}"
            );
        }

        if self.rect.area.is_empty() {
            return;
        }
        assert!(
            !self.viewport.is_dirty() && self.head_position().is_some(),
            "ensure_cursor_visible rebuilds the wrap and scrolls the head on screen"
        );
        assert!(
            self.desired_col < self.rect.area.width(),
            "resize and rebuild_at clamp desired_col to the text width, got {}",
            self.desired_col
        );
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        buffer,
        frame::{Area, Frame},
        layout::{Canvas, Element},
        probe,
        theme::Tag,
    };

    /// What `source` paints in `text`: what was set, moved along with the edits since.
    pub(crate) fn paints_of(text: &Text, source: PaintSource) -> &[Paint] {
        text.paints.layer(source)
    }

    /// Where each glyph of the wrap of `text` is in the frame and the byte it starts at.
    pub(crate) fn glyph_cells(text: &Text) -> Vec<(CellPosition, usize)> {
        let wrap = text.viewport.wrap();
        wrap.slots()
            .filter_map(|(pos, slot)| {
                let Slot::Glyph(_) = slot else {
                    return None;
                };
                let start = wrap.glyph(slot).expect("a glyph slot has a glyph").start();
                Some((Text::cell_position(text.rect(), pos), start))
            })
            .collect()
    }

    /// A text `cols` columns wide and `rows` tall that shows `text`, with the default settings.
    pub(crate) fn text(text: &str, cols: u16, rows: u16) -> Text {
        let mut shown = Text::new(
            Rect::new(0, 0, Area::new(cols, rows)),
            TextSettings::default(),
        );
        shown.open_buffer(Buffer::from(text));
        shown.refresh_wrap();
        shown
    }

    /// Renders the text into a frame that is exactly as big as it is.
    pub(crate) fn rendered(shown: &mut Text) -> Frame {
        let mut frame = Frame::new(shown.rect.area, None);
        let rect = shown.rect;
        let theme = probe::theme();
        shown.render(rect, &mut Canvas::root(&mut frame, &theme));
        frame
    }

    /// Every action a user can reach in a text, to run on it and its read-only twin.
    pub(crate) fn every_action() -> Vec<TextAction> {
        let mut actions = vec![
            TextAction::Insert('x'),
            TextAction::Insert('\n'),
            TextAction::Delete,
            TextAction::DeleteSelection,
            TextAction::OpenLine,
            TextAction::CollapseSelection,
            TextAction::CollapseStart,
            TextAction::CollapseEnd,
            TextAction::OpenLineAbove,
            TextAction::SelectRow,
            TextAction::Revert,
        ];
        for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
            actions.push(TextAction::Mode(mode));
        }
        for direction in [Direction::Backward, Direction::Forward] {
            actions.extend(
                [
                    Motion::Horizontal,
                    Motion::Vertical,
                    Motion::Word,
                    Motion::Line,
                    Motion::Page,
                    Motion::File,
                ]
                .map(|motion| TextAction::Motion(motion(direction))),
            );
        }
        actions
    }

    #[test]
    fn a_read_only_text_refuses_exactly_what_changes_the_text_of_its_twin() {
        for action in every_action() {
            for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
                let mut twin = text("one\ntwo words\nthree", 20, 5);
                twin.perform(TextAction::Motion(Motion::Vertical(Direction::Forward)));
                twin.set_mode(mode);
                let mut read_only = twin.clone();
                read_only.set_read_only(true);
                let before = read_only.buffer().rope().to_string();

                twin.perform(action);
                read_only.perform(action);
                let after = twin.buffer().rope().to_string();
                let changed = after != before;

                assert_eq!(
                    read_only.buffer().rope().to_string(),
                    before,
                    "{action:?} in {mode:?} changed the text of a read-only text"
                );
                assert!(
                    changed
                        || (read_only.mode(), read_only.selection) == (twin.mode(), twin.selection),
                    "{action:?} in {mode:?} changes no text, so it is not refused"
                );
            }
        }
    }

    #[test]
    fn a_frozen_text_does_not_move_and_shows_no_cursor_until_it_is_thawed() {
        let mut shown = text("one\ntwo", 20, 5);
        shown.set_frozen(true);

        for action in every_action() {
            shown.perform(action);
        }
        let frame = rendered(&mut shown);

        assert_eq!(shown.buffer().rope().to_string(), "one\ntwo");
        assert_eq!((shown.mode(), shown.selection.head()), (Mode::Normal, 0));
        assert_eq!(frame.cursor(), None);
        assert!(
            frame
                .iter()
                .all(|(_, cell)| probe::cursor(cell).is_none() && !probe::is_on_line(cell)),
            "nothing of the selection is drawn"
        );

        shown.set_frozen(false);
        shown.perform(TextAction::Motion(Motion::Vertical(Direction::Forward)));
        assert_eq!(shown.selection.head(), 4, "it moves again");
    }

    #[test]
    fn what_the_owner_puts_in_is_not_refused() {
        let mut shown = text("abc", 20, 5);
        shown.set_read_only(true);

        shown.update(b"xyz").unwrap();
        assert_eq!(shown.buffer().rope().to_string(), "xyz");
        shown.open_buffer(Buffer::from("new"));

        assert_eq!(shown.buffer().rope().to_string(), "new");
    }

    #[test]
    fn the_selection_and_the_cursor_are_layers_over_the_text() {
        let mut shown = text("abcdef", 20, 2);
        shown.set_selection(Selection::new(0, 2), ColumnPolicy::Sync);

        let frame = rendered(&mut shown);

        let cell = |col: u16| frame.get(CellPosition::new(col, 0));
        let both = |col: u16| (probe::selected(cell(col)), probe::cursor(cell(col)));
        let normal = Some(Mode::Normal);
        assert_eq!(both(0), (normal, None), "the a is selected");
        assert_eq!(both(2), (normal, normal), "the head is both");
        assert_eq!(both(3), (None, None), "the d is neither");
    }

    #[test]
    fn the_selection_and_the_cursor_carry_the_mode_of_the_box() {
        let mut shown = text("abc", 20, 2);
        shown.set_selection(Selection::new(0, 1), ColumnPolicy::Sync);
        shown.set_mode(Mode::Insert);

        let frame = rendered(&mut shown);

        let cell = frame.get(CellPosition::new(1, 0));
        assert_eq!(
            (probe::selected(cell), probe::cursor(cell)),
            (Some(Mode::Insert), Some(Mode::Insert)),
            "a theme colors both by the mode the text box is in"
        );
    }

    /// The rows of the frame whose cells all carry the current line layer.
    fn rows_on_the_line(frame: &Frame) -> Vec<u16> {
        (0..frame.area().rows)
            .filter(|&row| frame.row(row).iter().all(probe::is_on_line))
            .collect()
    }

    #[test]
    fn the_whole_line_of_the_head_carries_the_line_layer_to_the_edge() {
        let mut shown = text("ab\ncccccccc\nd", 4, 8);
        shown.perform(TextAction::Motion(Motion::Vertical(Direction::Forward)));

        let frame = rendered(&mut shown);

        assert_eq!(
            rows_on_the_line(&frame),
            [1, 2, 3, 4],
            "every row of the wrapped line, blank cells to the edge included, and no other row"
        );
    }

    #[test]
    fn a_selection_over_the_line_keeps_both_layers() {
        let mut shown = text("abc", 6, 2);
        shown.set_selection(Selection::new(0, 1), ColumnPolicy::Sync);

        let frame = rendered(&mut shown);

        let cell = frame.get(CellPosition::new(0, 0));
        assert!(
            probe::is_on_line(cell) && probe::selected(cell).is_some(),
            "the layers don't replace each other"
        );
    }

    #[test]
    fn a_wrapped_row_ends_in_a_marker() {
        let mut shown = text("aaaaaaaa", 4, 3);

        let frame = rendered(&mut shown);

        let markers: Vec<_> = frame
            .iter()
            .filter(|(_, cell)| probe::is_content(cell, Tag::Marker))
            .collect();
        assert_eq!(markers.len(), 2, "3, 3 and 2 characters, so two wraps");
        assert_eq!(markers[0].1.grapheme.as_str_sanitize(), "↩");
    }

    #[test]
    fn settings_set_the_tab_width() {
        let mut shown = text("\tx", 20, 5);
        shown.set_selection(Selection::point(1), ColumnPolicy::Sync);
        shown.ensure_cursor_visible();
        assert_eq!(shown.head_position().unwrap().col, 4, "a tab is 4 wide");

        let mut settings = shown.settings();
        settings.tab_width = 2.try_into().unwrap();
        shown.set_settings(settings);
        shown.ensure_cursor_visible();
        assert_eq!(shown.settings(), settings);
        assert_eq!(shown.head_position().unwrap().col, 2, "a tab is 2 wide");
    }

    #[test]
    fn settings_set_the_scroll_margin() {
        let lines = "line\n".repeat(30);
        let none = TextSettings {
            scroll_margin: 0,
            ..TextSettings::default()
        };
        let two = TextSettings {
            scroll_margin: 2,
            ..TextSettings::default()
        };
        let mut shown = Text::new(Rect::new(0, 0, Area::new(20, 11)), none);
        shown.open_buffer(Buffer::from(lines.as_str()));
        for _ in 0..10 {
            shown.perform(TextAction::Motion(Motion::Vertical(Direction::Forward)));
        }
        assert_eq!(shown.head_position().unwrap().row, 10, "on the last row");
        shown.set_settings(two);
        assert_eq!(
            shown.head_position().unwrap().row,
            8,
            "the new margin scrolls the head off the last rows"
        );
    }

    #[test]
    fn the_settings_it_has_mark_nothing_to_draw() {
        let mut shown = text("\tx", 20, 5);
        let settings = shown.settings();
        assert_eq!(settings, TextSettings::default());

        shown.mark_drawn();
        shown.set_settings(settings);
        shown.set_tab_width(settings.tab_width);
        assert!(!shown.is_dirty(), "the same settings change nothing");

        shown.set_settings(TextSettings {
            scroll_margin: settings.scroll_margin + 1,
            ..settings
        });
        assert!(shown.is_dirty(), "another margin is drawn again");

        shown.mark_drawn();
        shown.set_tab_width(2.try_into().unwrap());
        assert!(shown.is_dirty(), "another tab width is drawn again");
    }

    #[test]
    fn collapse_selection_keeps_the_head() {
        let mut shown = text("hello world", 20, 5);
        shown.set_selection(Selection::new(0, 4), ColumnPolicy::Sync);
        shown.collapse_selection();
        assert_eq!(shown.selection, Selection::point(4), "the head stays");
    }

    #[test]
    fn set_selection_snaps_and_clamps() {
        // é is bytes 1..3
        let mut shown = text("aé b", 20, 5);
        shown.set_selection(Selection::point(2), ColumnPolicy::Sync);
        assert_eq!(
            shown.selection,
            Selection::point(1),
            "snaps into the grapheme start"
        );

        shown.set_selection(Selection::new(2, 100), ColumnPolicy::Sync);
        assert_eq!(
            shown.selection,
            Selection::new(1, 5),
            "clamps to the end of the buffer"
        );
        shown.check_invariants();
    }

    #[test]
    fn grapheme_bounds_from_the_wrap_match_the_rope() {
        // Combining marks, wide glyphs, tabs, CRLF and wrapped rows, most of it off screen
        let content = "e\u{301}a漢\t🦀\r\nb a line long enough to wrap\n\n".repeat(4);
        let shown = text(&content, 8, 6);
        for byte in 0..=content.len() + 1 {
            let start = shown.grapheme_start(byte);
            assert_eq!(
                start,
                shown.rope_grapheme_start(byte),
                "start of byte {byte}"
            );
            assert_eq!(
                shown.grapheme_end(start),
                shown.rope_grapheme_end(start),
                "end of the grapheme starting at {start}"
            );
        }
    }

    #[test]
    fn an_update_with_bytes_that_are_not_text_is_the_buffers_error_and_changes_nothing() {
        let mut shown = text("abcd", 20, 2);
        shown.set_paints(
            PaintSource::Tint,
            &mut vec![Paint {
                range: 1..3,
                tag: Tag::String,
            }],
        );
        let version = shown.buffer().version();

        let result = shown.update(b"caf\xe9");

        assert!(
            matches!(result, Err(Error::Buffer(buffer::Error::InvalidUtf8))),
            "got {result:?}"
        );
        assert_eq!(shown.buffer().rope().to_string(), "abcd");
        assert_eq!(shown.buffer().version(), version);
        assert_eq!(
            paints_of(&shown, PaintSource::Tint).len(),
            1,
            "nothing was forgotten"
        );
    }

    #[test]
    fn update_to_shorter_text_keeps_the_selection_inside() {
        let mut shown = text("hello world", 20, 5);
        shown.set_selection(Selection::new(6, 10), ColumnPolicy::Sync);
        shown.update(b"hi").unwrap();

        assert_eq!(shown.buffer.rope().to_string(), "hi");
        assert_eq!(
            (shown.selection.anchor(), shown.selection.head()),
            (2, 2),
            "both ends move back to the end of the new text"
        );
    }

    #[test]
    fn grapheme_start_ignores_an_out_of_date_wrap() {
        let mut shown = text("ab", 20, 5);
        // The mark joins a, the wrap still has b on byte 1
        shown.buffer.edit(1..1, "\u{301}");
        shown.viewport.mark_dirty();
        assert_eq!(shown.grapheme_start(1), 0, "reads the edited text");
    }

    #[test]
    fn render_covers_wide_tails_only() {
        let mut shown = text("a😀b\tc", 20, 2);
        let frame = rendered(&mut shown);
        let cell = |col: u16| frame.get(CellPosition::new(col, 0));

        assert_eq!(cell(1).grapheme.as_str(), "😀");
        assert!(!cell(1).covered, "the head prints");
        assert!(cell(2).covered, "the emoji already draws its tail");
        assert_eq!(cell(3).grapheme.as_str(), "b");
        assert!(!cell(3).covered);
        // The tab spans cols 4..8, its head prints one blank so the tails must too
        assert!(
            (4..8).all(|col| !cell(col).covered),
            "tab tails print blanks"
        );
        assert_eq!(cell(8).grapheme.as_str(), "c");
    }

    /// What the words of a language would be for "fn `main()` {}": the keyword and the function.
    fn words_of_main(shown: &mut Text) {
        let paints =
            [(0..2, Tag::Keyword), (3..7, Tag::Function)].map(|(range, tag)| Paint { range, tag });
        shown.set_paints(PaintSource::Words, &mut paints.to_vec());
    }

    #[test]
    fn render_colors_the_words() {
        let mut shown = text("fn main() {}", 20, 2);
        words_of_main(&mut shown);

        let frame = rendered(&mut shown);

        let is =
            |col: u16, content| probe::is_content(frame.get(CellPosition::new(col, 0)), content);
        let keyword = Tag::Keyword;
        assert!(is(0, keyword), "the f of fn");
        assert!(is(1, keyword), "the n of fn");
        assert!(is(2, Tag::Plain), "the space");
        assert!(is(3, Tag::Function), "the m of main");
    }

    /// A tint over the bytes `start..end`, drawn as `tag`.
    fn tint(shown: &mut Text, start: usize, end: usize, tag: Tag) {
        let paint = Paint {
            range: start..end,
            tag,
        };
        shown.set_paints(PaintSource::Tint, &mut vec![paint]);
    }

    #[test]
    fn a_tint_colors_the_glyphs_it_covers_and_leaves_the_tails_blank() {
        let mut shown = text("a😀b", 20, 2);
        tint(&mut shown, 1, 5, Tag::String);

        let frame = rendered(&mut shown);

        let is =
            |col: u16, content| probe::is_content(frame.get(CellPosition::new(col, 0)), content);
        assert!(is(0, Tag::Plain), "the a is outside the tint");
        assert!(is(1, Tag::String), "the emoji is inside it");
        assert!(
            is(2, Tag::Plain),
            "the tail of the emoji is a blank, and has no color"
        );
        assert!(is(3, Tag::Plain), "the b is outside it");
    }

    #[test]
    fn a_tint_is_over_the_words() {
        let mut shown = text("fn main() {}", 20, 2);
        words_of_main(&mut shown);
        tint(&mut shown, 1, 2, Tag::Comment);

        let frame = rendered(&mut shown);

        let is =
            |col: u16, content| probe::is_content(frame.get(CellPosition::new(col, 0)), content);
        assert!(is(0, Tag::Keyword), "the f is only the words'");
        assert!(
            is(1, Tag::Comment),
            "the n has both, and the tint is over it"
        );
    }

    #[test]
    fn a_frozen_text_still_draws_its_tint() {
        let mut shown = text("abc", 20, 2);
        tint(&mut shown, 0, 2, Tag::String);
        shown.set_frozen(true);

        let frame = rendered(&mut shown);

        let is =
            |col: u16, content| probe::is_content(frame.get(CellPosition::new(col, 0)), content);
        assert!(is(0, Tag::String));
        assert!(is(1, Tag::String));
        assert!(is(2, Tag::Plain));
    }

    #[test]
    fn a_tint_over_typed_text_goes_on_coloring_it_after_an_insert_inside_it() {
        let mut shown = text("abcd", 20, 2);
        tint(&mut shown, 1, 3, Tag::String);
        shown.set_selection(Selection::point(2), ColumnPolicy::Sync);

        shown.insert('x');
        let frame = rendered(&mut shown);

        let is =
            |col: u16, content| probe::is_content(frame.get(CellPosition::new(col, 0)), content);
        assert_eq!(frame.get(CellPosition::new(2, 0)).grapheme.as_str(), "x");
        assert!(is(0, Tag::Plain), "a, before the tint");
        assert!(is(1, Tag::String), "b, which was in it");
        assert!(is(2, Tag::String), "the x that was typed inside it");
        assert!(is(3, Tag::String), "c, which was in it");
        assert!(is(4, Tag::Plain), "d, after the tint");
    }

    /// The matches over the bytes from each start to each end, drawn as `Tag::SearchMatch`.
    fn match_over(shown: &mut Text, ranges: &[(usize, usize)]) {
        let mut matches = ranges
            .iter()
            .map(|&(start, end)| Paint {
                range: start..end,
                tag: Tag::SearchMatch,
            })
            .collect();
        shown.set_paints(PaintSource::Matches, &mut matches);
        assert!(matches.is_empty(), "the matches are taken, none left over");
    }

    /// Which columns of the first row are drawn as a match, an `x` for each that is.
    fn matches_drawn(frame: &Frame) -> String {
        let row = frame.row(0).iter();
        let drawn: String = row
            .map(|cell| if probe::is_match(cell) { 'x' } else { '.' })
            .collect();
        drawn.trim_end_matches('.').to_owned()
    }

    #[test]
    fn matches_are_drawn_as_matches_over_plain_text_until_they_are_replaced() {
        let mut shown = text("- ab ab", 20, 2);
        // The cursor is on the first byte, which is not a match
        match_over(&mut shown, &[(2, 4), (5, 7)]);
        assert_eq!(matches_drawn(&rendered(&mut shown)), "..xx.xx", "both");

        match_over(&mut shown, &[(2, 3), (5, 7)]);
        assert_eq!(
            matches_drawn(&rendered(&mut shown)),
            "..x..xx",
            "only the ones it was last given"
        );

        match_over(&mut shown, &[]);
        assert_eq!(matches_drawn(&rendered(&mut shown)), "", "none");
    }

    #[test]
    fn matches_are_drawn_on_the_tails_of_a_glyph_as_on_the_glyph() {
        let mut shown = text("a\u{1F600}b", 20, 2);
        match_over(&mut shown, &[(1, 5)]);

        assert_eq!(matches_drawn(&rendered(&mut shown)), ".xx");
    }

    #[test]
    fn the_selection_of_the_text_is_over_a_match() {
        let mut shown = text("ab ab", 20, 2);
        match_over(&mut shown, &[(0, 2), (3, 5)]);
        shown.set_selection(Selection::new(0, 1), ColumnPolicy::Sync);

        let frame = rendered(&mut shown);

        let selected = |col: u16| probe::selected(frame.get(CellPosition::new(col, 0)));
        assert_eq!(
            (selected(0), selected(1)),
            (Some(Mode::Normal), Some(Mode::Normal)),
            "the match is selected"
        );
        assert_eq!(
            matches_drawn(&frame),
            "...xx",
            "and only the other is a match"
        );
    }

    #[test]
    fn a_cursor_alone_on_a_match_leaves_the_match_under_it() {
        let mut shown = text("ab ab", 20, 2);
        match_over(&mut shown, &[(3, 5)]);
        let under_cursor = |shown: &mut Text| {
            let mut frame = rendered(shown);
            frame.set_cursor_shown(true);
            frame.finish_cursor();
            let cursor = frame.cursor().expect("the head is in view");
            (cursor, probe::is_match(frame.get(cursor)))
        };

        shown.set_selection(Selection::point(0), ColumnPolicy::Sync);
        assert_eq!(under_cursor(&mut shown), (CellPosition::new(0, 0), false));

        shown.set_selection(Selection::point(3), ColumnPolicy::Sync);
        assert_eq!(
            under_cursor(&mut shown),
            (CellPosition::new(3, 0), true),
            "the cell under the cursor stays a match, as the terminal shows it"
        );
        shown.set_selection(Selection::point(4), ColumnPolicy::Sync);
        assert_eq!(under_cursor(&mut shown), (CellPosition::new(4, 0), true));
    }

    #[test]
    fn a_frozen_text_draws_no_match_as_it_draws_no_selection() {
        let mut shown = text("ab ab", 20, 2);
        match_over(&mut shown, &[(0, 2), (3, 5)]);
        shown.set_frozen(true);

        assert_eq!(matches_drawn(&rendered(&mut shown)), "");
    }

    #[test]
    fn matches_follow_the_text_between_an_edit_and_the_next_time_they_are_set() {
        let mut shown = text("ab ab", 20, 2);
        match_over(&mut shown, &[(3, 5)]);
        shown.set_selection(Selection::point(0), ColumnPolicy::Sync);

        shown.insert('x');

        assert_eq!(
            paints_of(&shown, PaintSource::Matches),
            [Paint {
                range: 4..6,
                tag: Tag::SearchMatch
            }],
            "the match moved with its bytes, so no frame has it on others"
        );
        assert_eq!(matches_drawn(&rendered(&mut shown)), "....xx");
    }

    #[test]
    fn the_matches_in_a_draw_are_found_in_wrapped_text_in_order() {
        let mut shown = text("abcd efgh ijkl", 5, 4);
        match_over(&mut shown, &[(1, 3), (6, 8), (11, 13)]);

        let frame = rendered(&mut shown);

        let drawn: Vec<String> = (0..4)
            .map(|row| {
                frame
                    .row(row)
                    .iter()
                    .map(|cell| if probe::is_match(cell) { 'x' } else { '.' })
                    .collect()
            })
            .collect();
        // The rows after the first start with a marker of the wrap and a space
        assert_eq!(drawn, [".xx..", "...xx", ".....", "..xx."]);
    }

    #[test]
    fn the_terminal_cursor_sits_on_the_head() {
        let mut shown = text("abc", 20, 3);

        assert_eq!(shown.cursor_position(), Some(CellPosition::new(0, 0)));
        shown.move_selection(Motion::Horizontal(Direction::Forward), false);
        assert_eq!(
            shown.cursor_position(),
            Some(CellPosition::new(1, 0)),
            "one grapheme in"
        );
    }

    #[test]
    fn the_head_row_and_line_follow_the_wrap() {
        let mut shown = text("aaaaaaaa\nb", 4, 8);
        assert_eq!(shown.head_row_and_line(), Some((0, 0)));
        assert!(shown.rows_with_text() > 2, "the first line wraps");

        shown.perform(TextAction::Motion(Motion::File(Direction::Forward)));

        let (row, line) = shown.head_row_and_line().unwrap();
        assert_eq!(line, 1, "on the b");
        assert!(row > 1, "below the rows of the first line");
    }

    fn one_line(line: &str) -> Text {
        let mut shown = text("", 20, 3);
        shown.limit_lines(NonZeroUsize::MIN);
        shown.open_buffer(Buffer::from(line));
        shown
    }

    #[test]
    fn an_insert_is_cut_at_the_first_line_break_that_goes_over_the_limit() {
        let mut shown = one_line("");

        shown.perform(TextAction::Insert('a'));
        shown.perform(TextAction::Insert('\n'));
        shown.perform(TextAction::Insert('b'));

        assert_eq!(shown.buffer.rope().to_string(), "ab", "no second line");
    }

    #[test]
    fn open_line_does_nothing_at_the_limit_and_leaves_the_cursor() {
        let mut shown = one_line("abc");
        shown.perform(TextAction::Motion(Motion::File(Direction::Backward)));

        shown.perform(TextAction::OpenLine);

        assert_eq!(shown.buffer.rope().to_string(), "abc");
        assert_eq!(shown.selection, Selection::point(0), "the cursor stayed");
    }

    #[test]
    fn a_buffer_past_the_limit_is_cut_when_it_is_shown() {
        let shown = one_line("first\r\nsecond\nthird");

        assert_eq!(shown.buffer.rope().to_string(), "first");
    }

    #[test]
    fn a_revert_is_cut_to_the_limit_too() {
        let mut shown = one_line("");
        shown.limit_lines(NonZeroUsize::new(2).unwrap());
        shown.open_buffer(Buffer::from("a\nb"));
        shown.limit_lines(NonZeroUsize::MIN);
        shown.perform(TextAction::Insert('x'));

        shown.perform(TextAction::Revert);

        assert_eq!(
            shown.buffer.rope().to_string(),
            "a",
            "not the clean two lines"
        );
    }

    #[test]
    fn a_limit_of_several_lines_allows_breaks_up_to_it() {
        let mut shown = text("", 20, 3);
        shown.limit_lines(NonZeroUsize::new(2).unwrap());

        for key in ['a', '\n', 'b', '\n', 'c'] {
            shown.perform(TextAction::Insert(key));
        }

        assert_eq!(
            shown.buffer.rope().to_string(),
            "a\nbc",
            "the second break is refused"
        );
    }

    #[test]
    fn a_box_says_the_rows_its_wrapped_text_takes() {
        let mut shown = text("aaaaaaaa", 4, 1);

        let rows = shown.rows(4, 10);
        shown.resize(Rect::new(0, 0, Area::new(4, 10)));

        assert_eq!(usize::from(rows), shown.rows_with_text(), "as it lays out");
        assert!(rows > 1, "the one line wraps");
        assert_eq!(shown.rows(4, 2), 2, "never more than asked for");
        assert_eq!(shown.rows(20, 10), 1);
        assert_eq!(shown.rows(0, 10), 0, "nothing fits");
    }

    #[test]
    fn a_growable_box_that_fits_its_text_keeps_the_first_line_on_top() {
        let mut shown = text("a\nb\nc", 10, 1);
        shown.set_growable();
        shown.perform(TextAction::Motion(Motion::File(Direction::Forward)));

        shown.resize(Rect::new(0, 0, Area::new(10, 3)));

        assert_eq!(
            shown.head_position().map(|pos| pos.row),
            Some(2),
            "the margin doesn't push the first line out"
        );
    }
}
