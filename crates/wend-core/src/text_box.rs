use std::{mem, num::NonZeroUsize, ops, sync::Arc};

use wend_term::number;
use wend_ui::Handled;

use crate::{
    buffer::{Buffer, Change, Changes},
    config::{Config, Target},
    diagnostics::Severity,
    frame::{CellPosition, Content, Rect},
    input::{
        Mode,
        action::{Action, OverlayKind, TextBoxAction},
        key::Key,
    },
    syntax::{Grammar, Highlight, LanguageTag, Loader},
};

pub(crate) mod annotations;
use annotations::Annotations;
mod edit;
mod error;
mod find;
pub(crate) mod hover_box;
pub(crate) mod search_box;
mod units;
pub use error::{Error, Result};
use find::FindPrompt;
mod grapheme;
pub(crate) mod input_box;
mod spans;
use spans::Spans;
mod styled;
pub(crate) use styled::StyledText;
mod wrap;
use wrap::{Glyph, ScrollOffset, Slot, SlotPosition, Wrap};
mod motion;
use motion::WordClass;
pub use motion::{Direction, Motion};
mod render;
mod search;
use search::Searching;
mod selection;
pub use selection::Selection;
mod limits;
use limits::Limits;
mod viewport;
use viewport::Viewport;
mod keymap;
use keymap::Keymap;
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

/// Shows a buffer in a rectangle of the frame, with a selection, and fills all of it with text.
///
/// After every public call both ends of the selection sit on grapheme starts, the head
/// is on screen and `desired_col` is inside the width. A read-only box holds the text its owner
/// last gave it, whatever keys it was given. While the prompt that searches the text is open it
/// holds the keys, and the selection it goes back to is kept. A frozen box has no prompt open.
/// A growable box is scrolled to the top while all of its text fits. What is marked as wrong is
/// kept in the order it starts, none of it empty. It shows the annotations it is given, and
/// shows no box next to the cursor while what that says is lent to its owner. Every change to
/// what is drawn marks the box dirty, which only drawing it, or `mark_drawn`, takes back.
/// `check_invariants` checks them, but for the last, which `Editor` checks on the frames it
/// skips.
#[derive(Debug, Clone)]
pub struct TextBox {
    buffer: Buffer,
    rect: Rect,
    /// What the keys of the prompt and the settings of its text are made from.
    config: Config,
    /// The prompt that searches the text, while it is open.
    find: Option<Box<FindPrompt>>,
    viewport: Viewport,
    selection: Selection,
    /// Scratch space for `render`, kept so that its memory is reused.
    open_highlights: Vec<(usize, Highlight)>,
    /// The bytes drawn as wrong, and how badly, in the order they start and none empty. They
    /// are the owner's, who sets them again when the text changes.
    marks: Vec<(ops::Range<usize>, Severity)>,
    annotations: Annotations,
    /// Stretches of the text drawn as their owner says, in the order they start, for text that
    /// has no syntax to color it.
    tints: Vec<(ops::Range<usize>, Content)>,
    /// Scratch space for the marks of `set_annotations`, kept so that its memory is reused.
    next_marks: Vec<(ops::Range<usize>, Severity)>,
    /// Scratch space for `render`, kept so that its memory is reused.
    open_marks: Vec<(usize, Severity)>,
    /// Scratch space for `word_backward`, kept so that its memory is reused.
    word_scratch: Vec<(usize, WordClass)>,
    /// Scratch space for building inserted line breaks and indentation, kept so that its memory
    /// is reused.
    edit_scratch: String,

    desired_col: usize,

    /// How many lines the text may have, and whether the user may change it. Only the owner
    /// changes a read-only box's text, with `open_buffer`, `update` and `limit_lines`.
    limits: Limits,
    searching: Searching,

    mode: Mode,
    /// The line a frozen box draws as the current one, since it shows no cursor to have one.
    marked_line: Option<usize>,
    /// Whether anything that is drawn may have changed since it was.
    is_dirty: bool,
    /// The keys of who the box is for and the combo being typed, so each text box answers to
    /// its own keys.
    keymap: Keymap,
}

impl TextBox {
    /// Fails when the keys of `config` for `target` can't make key trees.
    pub fn new(rect: Rect, config: &Config, target: Target) -> Result<Self> {
        let buffer = Buffer::new();
        let mut text_box = Self {
            buffer,
            rect,
            config: config.clone(),
            find: None,
            viewport: Viewport::new(rect.area, config.text.tab_width, config.scroll.margin),
            selection: Selection::point(0),
            open_highlights: vec![],
            marks: vec![],
            annotations: Annotations::default(),
            tints: vec![],
            next_marks: vec![],
            open_marks: vec![],
            word_scratch: vec![],
            edit_scratch: String::new(),

            desired_col: 0,

            limits: Limits::default(),
            searching: Searching::default(),

            mode: Mode::Normal,
            marked_line: None,
            is_dirty: true,
            keymap: Keymap::new(&config.keys, target)?,
        };
        // `resize` does nothing for the rect the text box already has
        text_box.refresh_wrap();
        Ok(text_box)
    }

    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.is_dirty |= self.mode != mode;
        self.mode = mode;
    }

    /// Makes the box ignore everything that would change how it is drawn, its keys and actions
    /// for motions, scrolling, modes, edits and find, and draw no cursor or selection. What its
    /// keys run for others still reaches them, and its owner can still change the text.
    pub fn set_frozen(&mut self, is_frozen: bool) {
        if is_frozen {
            self.close_find();
        }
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

    /// Feeds `key` to the text box's keys and runs the actions of the text box's own group. The
    /// others are added to `requests` for their owners to run, which this clears first.
    ///
    /// The key is ignored when it left the mode and the selection as they were, was no part of a
    /// combo and asked nothing of the owner, which is how an owner knows that an escape is its
    /// to use.
    pub fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Handled {
        requests.clear();
        self.is_dirty = true;
        if self.find.is_some() {
            self.find_key_press(key, requests);
            self.check_invariants();
            return Handled::Consumed;
        }
        let before = (self.mode, self.selection);
        let was_pending = self.keymap.is_pending(self.mode);
        // The keymap stays borrowed while it is read, so the actions are copied out first, so
        // the text box can run them
        let pressed = self.keymap.press_copied(self.mode, key);
        for action in &pressed {
            match action {
                Action::TextBox(_) if self.limits.is_frozen() => {}
                Action::TextBox(TextBoxAction::InsertTyped) => self.insert_typed(key),
                Action::TextBox(action) => self.perform(*action),
                Action::Editor(_) | Action::Scratch(_) | Action::Overlay(_) => {
                    requests.push(action.clone());
                }
            }
        }
        self.keymap.give_back(pressed);
        self.check_invariants();
        let is_unchanged = before == (self.mode, self.selection);
        let is_combo = was_pending || self.keymap.is_pending(self.mode);
        if is_unchanged && !is_combo && requests.is_empty() {
            Handled::Ignored
        } else {
            Handled::Consumed
        }
    }

    /// Whether a combo is waiting for its next key.
    pub(crate) fn is_combo_pending(&self) -> bool {
        self.keymap.is_pending(self.mode)
    }

    /// Returns the pending combo prefix and available next-key hints when a combo is pending.
    #[must_use]
    /// Replaces `out` with the sorted `(next_key, description)` hints for the active combo prefix
    /// and returns the pending prefix slice, or `None` when no multi-key combo is pending.
    pub(crate) fn pending_hints<'a>(
        &'a self,
        out: &mut Vec<(Key, &'static str)>,
    ) -> Option<&'a [Key]> {
        self.keymap.pending_hints(self.mode, out)
    }

    /// Inserts the character `key` types, nothing for a key that types none.
    fn insert_typed(&mut self, key: Key) {
        if let Some(character) = key.character() {
            self.insert(character);
        }
    }

    /// Does what `action` says to the text, the selection or the mode.
    pub fn perform(&mut self, action: TextBoxAction) {
        if self.limits.is_frozen() {
            return;
        }
        self.is_dirty = true;
        // An action from outside is for the text, so a box that reads it is done
        self.end_hover();
        match action {
            TextBoxAction::Motion(motion) => {
                self.move_selection(motion, matches!(self.mode, Mode::Select));
            }
            TextBoxAction::Mode(mode) => self.mode = mode,
            TextBoxAction::CollapseSelection => self.collapse_selection(),
            TextBoxAction::CollapseStart => self.collapse_start(),
            TextBoxAction::CollapseEnd => self.collapse_end(),
            TextBoxAction::Insert(c) => self.insert(c),
            // Needs the key that ran it, which only `key_press` has
            TextBoxAction::InsertTyped => {}
            TextBoxAction::Find => self.open_find(),
            TextBoxAction::Delete => self.delete(),
            TextBoxAction::DeleteSelection => self.delete_selection(),
            TextBoxAction::SelectRow => self.select_row(),
            TextBoxAction::OpenLine => self.new_line(),
            TextBoxAction::OpenLineAbove => self.new_line_above(),
            TextBoxAction::Revert => self.revert(),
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

    /// Draws the stretches `tints` as they say, which are in the order they start and apart.
    /// They are of the text as it is, so a new buffer has none.
    pub(crate) fn set_tints(&mut self, tints: &[(ops::Range<usize>, Content)]) {
        self.tints.clear();
        self.tints.extend_from_slice(tints);
        self.is_dirty = true;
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

    /// Sets the language of the shown buffer, see `Buffer::set_language`. It leaves the text
    /// alone, so the wrap and the selection stay as they are.
    pub fn set_language(&mut self, language: Option<LanguageTag>) {
        self.buffer.set_language(language);
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Gives the shown buffer `grammar`, see `Buffer::attach`.
    pub(crate) fn attach(&mut self, grammar: &Arc<Grammar>) {
        self.buffer.attach(grammar);
        self.is_dirty = true;
        self.check_invariants();
    }

    /// The names of the languages the shown text uses that nothing has said what they mean yet,
    /// see `Buffer::waiting_injections`.
    pub(crate) fn waiting_injections(&self) -> impl Iterator<Item = &str> {
        self.buffer.waiting_injections()
    }

    /// Says which grammar the language `name` is written with, see `Buffer::resolve_injection`.
    pub(crate) fn resolve_injection(&mut self, name: &str, grammar: Option<&Arc<Grammar>>) {
        self.buffer.resolve_injection(name, grammar);
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Brings the shown buffer's syntax up to date with its text, see `Buffer::reparse`.
    pub(crate) fn reparse(&mut self, loader: &mut Loader) -> Result<()> {
        let result = self.buffer.reparse(loader).map_err(Error::from);
        self.check_invariants();
        result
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
        self.buffer.edit(end..end, text);
        self.clip_to_line_limit();
        self.owner_changed_text();
        self.viewport.mark_dirty();
        self.set_selection(self.selection, ColumnPolicy::Keep);
        self.check_invariants();
    }

    /// Takes in the file's new contents. The selection keeps its bytes as far as the new
    /// text reaches, the same way a revert does.
    pub fn update(&mut self, bytes: &[u8]) -> Result<()> {
        let result = self.buffer.update(bytes);
        if result.is_ok() {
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

    /// Follows the scroll, text and line number settings and the keys of `config` from the
    /// next frame on. A config that fails leaves the text box as it was.
    pub fn set_config(&mut self, config: &Config) -> Result<()> {
        let result = self.try_set_config(config);
        self.check_invariants();
        result
    }

    fn try_set_config(&mut self, config: &Config) -> Result<()> {
        if self.find.is_some() {
            config.keys.trees(Target::Overlay(OverlayKind::Find))?;
        }
        self.keymap.set_keys(&config.keys)?;
        if let Some(find) = self.find.as_deref_mut() {
            find.set_config(config)?;
        }
        self.config.clone_from(config);
        self.viewport
            .set_config(config.scroll.margin, config.text.tab_width);
        self.set_selection(self.selection, ColumnPolicy::Sync);
        // What of the annotations is shown is the config's to say
        self.annotations.forget_hover();
        self.show_annotations();
        Ok(())
    }

    /// Sets the columns between tab stops, from the next frame on.
    pub fn set_tab_width(&mut self, tab_width: NonZeroUsize) {
        self.viewport.set_tab_width(tab_width);
        self.set_selection(self.selection, ColumnPolicy::Sync);
        self.check_invariants();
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

    /// The screen rows on which a line ends: the row, the line, and the columns of the row
    /// that the line takes.
    pub(crate) fn line_ends(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        let wrap = self.viewport.wrap();
        (0..self.rect.area.height()).filter_map(move |row| {
            let metadata = wrap.row_metadata(row)?;
            let is_end = match wrap.row_metadata(row + 1) {
                Some(next) => next.line != metadata.line,
                // The bottom row, past which the line may go on
                None => metadata.to_byte >= self.line_end(metadata.line),
            };
            is_end.then_some((row, metadata.line, metadata.len))
        })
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
        self.end_hover();
        mem::swap(&mut new_buffer, &mut self.buffer);
        self.tints.clear();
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
        self.annotations.check_invariants();

        self.buffer.check_invariants();
        assert!(
            self.marks.is_sorted_by_key(|(range, _)| range.start)
                && self.marks.iter().all(|(range, _)| !range.is_empty()),
            "set_annotations sorts them and widens the empty ones"
        );
        assert!(
            self.tints.iter().all(|(range, _)| range.start <= range.end)
                && self
                    .tints
                    .windows(2)
                    .all(|pair| pair[0].0.end <= pair[1].0.start),
            "tints are in order and disjoint"
        );
        assert!(
            !self.limits.is_frozen() || self.find.is_none(),
            "freezing closes the prompt, and a frozen box opens none"
        );
        if let Some(find) = &self.find {
            find.check_invariants();
        }
        self.limits.check_invariants(self.buffer.rope());
        self.keymap.check_invariants();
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
        frame::{Area, Content, Frame},
        input::key::KeyCode,
        layout::{Canvas, Element},
        probe,
        syntax::{self, LanguageTag},
    };

    /// A text box `cols` columns wide and `rows` tall that shows `text`.
    pub(crate) fn text_box(text: &str, cols: u16, rows: u16) -> TextBox {
        let mut text_box = TextBox::new(
            Rect::new(0, 0, Area::new(cols, rows)),
            &Config::default(),
            Target::TextBox,
        )
        .unwrap();
        text_box.open_buffer(Buffer::from(text));
        text_box.refresh_wrap();
        text_box
    }

    /// Renders the text box into a frame that is exactly as big as it is.
    fn rendered(text_box: &mut TextBox) -> Frame {
        let mut frame = Frame::new(text_box.rect.area, None);
        let rect = text_box.rect;
        let theme = probe::theme();
        text_box.render(rect, &mut Canvas::root(&mut frame, &theme));
        frame
    }

    /// Every action a user can reach, to run on a box and its read-only twin.
    fn every_action() -> Vec<TextBoxAction> {
        let mut actions = vec![
            TextBoxAction::Insert('x'),
            TextBoxAction::Insert('\n'),
            TextBoxAction::Delete,
            TextBoxAction::DeleteSelection,
            TextBoxAction::OpenLine,
            TextBoxAction::CollapseSelection,
            TextBoxAction::CollapseStart,
            TextBoxAction::CollapseEnd,
            TextBoxAction::OpenLineAbove,
            TextBoxAction::SelectRow,
            TextBoxAction::Revert,
            TextBoxAction::Find,
        ];
        for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
            actions.push(TextBoxAction::Mode(mode));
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
                    Motion::Match,
                ]
                .map(|motion| TextBoxAction::Motion(motion(direction))),
            );
        }
        actions
    }

    #[test]
    fn a_read_only_box_refuses_exactly_what_changes_the_text_of_its_twin() {
        for action in every_action() {
            for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
                let mut twin = text_box("one\ntwo words\nthree", 20, 5);
                twin.perform(TextBoxAction::Motion(Motion::Vertical(Direction::Forward)));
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
                    "{action:?} in {mode:?} changed the text of a read-only box"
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
    fn what_the_owner_puts_in_is_not_refused() {
        let mut text_box = text_box("abc", 20, 5);
        text_box.set_read_only(true);

        text_box.update(b"xyz").unwrap();
        assert_eq!(text_box.buffer().rope().to_string(), "xyz");
        text_box.open_buffer(Buffer::from("new"));

        assert_eq!(text_box.buffer().rope().to_string(), "new");
    }

    #[test]
    fn the_selection_and_the_cursor_are_layers_over_the_text() {
        let mut text_box = text_box("abcdef", 20, 2);
        text_box.set_selection(Selection::new(0, 2), ColumnPolicy::Sync);

        let frame = rendered(&mut text_box);

        let cell = |col: u16| frame.get(CellPosition::new(col, 0));
        let both = |col: u16| (probe::selected(cell(col)), probe::cursor(cell(col)));
        let normal = Some(Mode::Normal);
        assert_eq!(both(0), (normal, None), "the a is selected");
        assert_eq!(both(2), (normal, normal), "the head is both");
        assert_eq!(both(3), (None, None), "the d is neither");
    }

    #[test]
    fn the_selection_and_the_cursor_carry_the_mode_of_the_box() {
        let mut text_box = text_box("abc", 20, 2);
        text_box.set_selection(Selection::new(0, 1), ColumnPolicy::Sync);
        text_box.set_mode(Mode::Insert);

        let frame = rendered(&mut text_box);

        let cell = frame.get(CellPosition::new(1, 0));
        assert_eq!(
            (probe::selected(cell), probe::cursor(cell)),
            (Some(Mode::Insert), Some(Mode::Insert)),
            "a theme colors both by the mode the text box is in"
        );
    }

    /// Which columns of the first row are drawn as a match, an `x` for each that is.
    fn matches_drawn(text_box: &mut TextBox) -> String {
        let frame = rendered(text_box);
        let row = frame.row(0).iter();
        let drawn: String = row
            .map(|cell| if probe::is_match(cell) { 'x' } else { '.' })
            .collect();
        drawn.trim_end_matches('.').to_owned()
    }

    #[track_caller]
    fn check_matches(text: &str, query: &str, expected: &str) {
        let mut text_box = text_box(text, 20, 8);
        text_box.set_query(query);
        assert_eq!(
            matches_drawn(&mut text_box),
            expected,
            "{query:?} in {text:?}"
        );
    }

    #[test]
    fn every_match_of_the_query_is_drawn_as_one() {
        check_matches("- ab ab AB", "ab", "..xx.xx.xx");
        check_matches("- ab ab AB", "AB", "........xx");
        check_matches("- aaa", "aa", "..xxx");
        check_matches("- 字a 字", "字", "..xx..xx");
        check_matches("- ab", "x", "");
        check_matches("- ab", "", "");
    }

    #[test]
    fn a_match_that_starts_above_the_first_visible_row_is_drawn() {
        let mut text_box = text_box("aaabcd\nx\ny", 4, 2);
        text_box.set_query("abcd");
        text_box.rebuild_at(ScrollOffset { line: 0, row: 1 });
        text_box.set_selection(Selection::point(5), ColumnPolicy::Sync);

        let frame = rendered(&mut text_box);

        assert!(
            frame.iter().any(|(_, cell)| probe::is_match(cell)),
            "the part of it that is on screen"
        );
    }

    #[test]
    fn the_selection_goes_over_a_match() {
        let mut text_box = text_box("ab ab", 20, 2);
        text_box.set_query("ab");
        text_box.set_selection(Selection::new(0, 1), ColumnPolicy::Sync);

        assert_eq!(matches_drawn(&mut text_box), "...xx");
    }

    #[test]
    fn matches_follow_the_prompt_as_it_is_typed_and_stay_after_it_is_confirmed() {
        let mut text_box = text_box("- ab ab\n\n\n\n\n", 20, 8);
        text_box.set_searchable(true);
        text_box.perform(TextBoxAction::Find);
        let mut requests = vec![];
        for c in "ab".chars() {
            text_box.key_press(Key::new(KeyCode::Char(c)), &mut requests);
        }
        assert_eq!(
            matches_drawn(&mut text_box),
            ".....xx",
            "the first is selected"
        );

        text_box.key_press(Key::new(KeyCode::Enter), &mut requests);
        text_box.set_selection(Selection::point(0), ColumnPolicy::Sync);
        assert_eq!(matches_drawn(&mut text_box), "..xx.xx");

        text_box.perform(TextBoxAction::Find);
        assert_eq!(
            matches_drawn(&mut text_box),
            "",
            "a new prompt has no query yet"
        );
        text_box.key_press(Key::new(KeyCode::Enter), &mut requests);
        assert_eq!(
            matches_drawn(&mut text_box),
            "",
            "confirming nothing clears it"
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
        let mut text_box = text_box("ab\ncccccccc\nd", 4, 8);
        text_box.perform(TextBoxAction::Motion(Motion::Vertical(Direction::Forward)));

        let frame = rendered(&mut text_box);

        assert_eq!(
            rows_on_the_line(&frame),
            [1, 2, 3, 4],
            "every row of the wrapped line, blank cells to the edge included, and no other row"
        );
    }

    #[test]
    fn a_selection_over_the_line_keeps_both_layers() {
        let mut text_box = text_box("abc", 6, 2);
        text_box.set_selection(Selection::new(0, 1), ColumnPolicy::Sync);

        let frame = rendered(&mut text_box);

        let cell = frame.get(CellPosition::new(0, 0));
        assert!(
            probe::is_on_line(cell) && probe::selected(cell).is_some(),
            "the layers don't replace each other"
        );
    }

    #[test]
    fn a_wrapped_row_ends_in_a_marker() {
        let mut text_box = text_box("aaaaaaaa", 4, 3);

        let frame = rendered(&mut text_box);

        let markers: Vec<_> = frame
            .iter()
            .filter(|(_, cell)| probe::is_content(cell, Content::Marker))
            .collect();
        assert_eq!(markers.len(), 2, "3, 3 and 2 characters, so two wraps");
        assert_eq!(markers[0].1.grapheme.as_str_sanitize(), "↩");
    }

    #[test]
    fn a_config_sets_the_tab_width() {
        let mut text_box = text_box("\tx", 20, 5);
        text_box.set_selection(Selection::point(1), ColumnPolicy::Sync);
        text_box.ensure_cursor_visible();
        assert_eq!(text_box.head_position().unwrap().col, 4, "a tab is 4 wide");

        let mut config = Config::default();
        config.text.tab_width = 2.try_into().unwrap();
        text_box.set_config(&config).unwrap();
        text_box.ensure_cursor_visible();
        assert_eq!(text_box.head_position().unwrap().col, 2, "a tab is 2 wide");
    }

    #[test]
    fn collapse_selection_keeps_the_head() {
        let mut text_box = text_box("hello world", 20, 5);
        text_box.set_selection(Selection::new(0, 4), ColumnPolicy::Sync);
        text_box.collapse_selection();
        assert_eq!(text_box.selection, Selection::point(4), "the head stays");
    }

    #[test]
    fn set_selection_snaps_and_clamps() {
        // é is bytes 1..3
        let mut text_box = text_box("aé b", 20, 5);
        text_box.set_selection(Selection::point(2), ColumnPolicy::Sync);
        assert_eq!(
            text_box.selection,
            Selection::point(1),
            "snaps into the grapheme start"
        );

        text_box.set_selection(Selection::new(2, 100), ColumnPolicy::Sync);
        assert_eq!(
            text_box.selection,
            Selection::new(1, 5),
            "clamps to the end of the buffer"
        );
        text_box.check_invariants();
    }

    #[test]
    fn grapheme_bounds_from_the_wrap_match_the_rope() {
        // Combining marks, wide glyphs, tabs, CRLF and wrapped rows, most of it off screen
        let text = "e\u{301}a漢\t🦀\r\nb a line long enough to wrap\n\n".repeat(4);
        let text_box = text_box(&text, 8, 6);
        for byte in 0..=text.len() + 1 {
            let start = text_box.grapheme_start(byte);
            assert_eq!(
                start,
                text_box.rope_grapheme_start(byte),
                "start of byte {byte}"
            );
            assert_eq!(
                text_box.grapheme_end(start),
                text_box.rope_grapheme_end(start),
                "end of the grapheme starting at {start}"
            );
        }
    }

    #[test]
    fn update_to_shorter_text_keeps_the_selection_inside() {
        let mut text_box = text_box("hello world", 20, 5);
        text_box.set_selection(Selection::new(6, 10), ColumnPolicy::Sync);
        text_box.update(b"hi").unwrap();

        assert_eq!(text_box.buffer.rope().to_string(), "hi");
        assert_eq!(
            (text_box.selection.anchor(), text_box.selection.head()),
            (2, 2),
            "both ends move back to the end of the new text"
        );
    }

    #[test]
    fn grapheme_start_ignores_an_out_of_date_wrap() {
        let mut text_box = text_box("ab", 20, 5);
        // The mark joins a, the wrap still has b on byte 1
        text_box.buffer.edit(1..1, "\u{301}");
        text_box.viewport.mark_dirty();
        assert_eq!(text_box.grapheme_start(1), 0, "reads the edited text");
    }

    #[test]
    fn render_covers_wide_tails_only() {
        let mut text_box = text_box("a😀b\tc", 20, 2);
        let frame = rendered(&mut text_box);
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

    #[test]
    fn render_colors_the_highlighted_text() {
        let (mut loader, grammar) = syntax::tests::rust();
        let mut text_box = text_box("fn main() {}", 20, 2);
        text_box.set_language(Some(LanguageTag::new("rust")));
        text_box.attach(&grammar);
        text_box.reparse(&mut loader).unwrap();

        let frame = rendered(&mut text_box);

        let is =
            |col: u16, content| probe::is_content(frame.get(CellPosition::new(col, 0)), content);
        let keyword = Content::Text(Highlight::Keyword);
        assert!(is(0, keyword), "the f of fn");
        assert!(is(1, keyword), "the n of fn");
        assert!(is(2, Content::Plain), "the space");
        assert!(is(3, Content::Text(Highlight::Function)), "the m of main");
    }

    #[test]
    fn the_terminal_cursor_sits_on_the_head() {
        let mut text_box = text_box("abc", 20, 3);

        assert_eq!(text_box.cursor_position(), Some(CellPosition::new(0, 0)));
        text_box.move_selection(Motion::Horizontal(Direction::Forward), false);
        assert_eq!(
            text_box.cursor_position(),
            Some(CellPosition::new(1, 0)),
            "one grapheme in"
        );
    }

    #[test]
    fn the_head_row_and_line_follow_the_wrap() {
        let mut text_box = text_box("aaaaaaaa\nb", 4, 8);
        assert_eq!(text_box.head_row_and_line(), Some((0, 0)));
        assert!(text_box.rows_with_text() > 2, "the first line wraps");

        text_box.perform(TextBoxAction::Motion(Motion::File(Direction::Forward)));

        let (row, line) = text_box.head_row_and_line().unwrap();
        assert_eq!(line, 1, "on the b");
        assert!(row > 1, "below the rows of the first line");
    }

    fn one_line(text: &str) -> TextBox {
        let mut text_box = text_box("", 20, 3);
        text_box.limit_lines(NonZeroUsize::MIN);
        text_box.open_buffer(Buffer::from(text));
        text_box
    }

    #[test]
    fn an_insert_is_cut_at_the_first_line_break_that_goes_over_the_limit() {
        let mut text_box = one_line("");

        text_box.perform(TextBoxAction::Insert('a'));
        text_box.perform(TextBoxAction::Insert('\n'));
        text_box.perform(TextBoxAction::Insert('b'));

        assert_eq!(text_box.buffer.rope().to_string(), "ab", "no second line");
    }

    #[test]
    fn open_line_does_nothing_at_the_limit_and_leaves_the_cursor() {
        let mut text_box = one_line("abc");
        text_box.perform(TextBoxAction::Motion(Motion::File(Direction::Backward)));

        text_box.perform(TextBoxAction::OpenLine);

        assert_eq!(text_box.buffer.rope().to_string(), "abc");
        assert_eq!(text_box.selection, Selection::point(0), "the cursor stayed");
    }

    #[test]
    fn a_buffer_past_the_limit_is_cut_when_it_is_shown() {
        let text_box = one_line("first\r\nsecond\nthird");

        assert_eq!(text_box.buffer.rope().to_string(), "first");
    }

    #[test]
    fn a_revert_is_cut_to_the_limit_too() {
        let mut text_box = one_line("");
        text_box.limit_lines(NonZeroUsize::new(2).unwrap());
        text_box.open_buffer(Buffer::from("a\nb"));
        text_box.limit_lines(NonZeroUsize::MIN);
        text_box.perform(TextBoxAction::Insert('x'));

        text_box.perform(TextBoxAction::Revert);

        assert_eq!(
            text_box.buffer.rope().to_string(),
            "a",
            "not the clean two lines"
        );
    }

    #[test]
    fn a_limit_of_several_lines_allows_breaks_up_to_it() {
        let mut text_box = text_box("", 20, 3);
        text_box.limit_lines(NonZeroUsize::new(2).unwrap());

        for key in ['a', '\n', 'b', '\n', 'c'] {
            text_box.perform(TextBoxAction::Insert(key));
        }

        assert_eq!(
            text_box.buffer.rope().to_string(),
            "a\nbc",
            "the second break is refused"
        );
    }

    #[test]
    fn a_frozen_box_does_not_move_and_shows_no_cursor_until_it_is_thawed() {
        let mut text_box = text_box("one\ntwo", 20, 5);
        text_box.set_frozen(true);

        for action in every_action() {
            text_box.perform(action);
        }
        let frame = rendered(&mut text_box);

        assert_eq!(text_box.buffer().rope().to_string(), "one\ntwo");
        assert_eq!(
            (text_box.mode(), text_box.selection.head()),
            (Mode::Normal, 0)
        );
        assert!(!text_box.is_finding(), "find is ignored too");
        assert_eq!(frame.cursor(), None);
        assert!(
            frame
                .iter()
                .all(|(_, cell)| probe::cursor(cell).is_none() && !probe::is_on_line(cell)),
            "nothing of the selection is drawn"
        );

        text_box.set_frozen(false);
        text_box.perform(TextBoxAction::Motion(Motion::Vertical(Direction::Forward)));
        assert_eq!(text_box.selection.head(), 4, "it moves again");
    }

    #[test]
    fn a_box_says_the_rows_its_wrapped_text_takes() {
        let mut text_box = text_box("aaaaaaaa", 4, 1);

        let rows = text_box.rows(4, 10);
        text_box.resize(Rect::new(0, 0, Area::new(4, 10)));

        assert_eq!(
            usize::from(rows),
            text_box.rows_with_text(),
            "as it lays out"
        );
        assert!(rows > 1, "the one line wraps");
        assert_eq!(text_box.rows(4, 2), 2, "never more than asked for");
        assert_eq!(text_box.rows(20, 10), 1);
        assert_eq!(text_box.rows(0, 10), 0, "nothing fits");
    }

    #[test]
    fn a_growable_box_that_fits_its_text_keeps_the_first_line_on_top() {
        let mut text_box = text_box("a\nb\nc", 10, 1);
        text_box.set_growable();
        text_box.perform(TextBoxAction::Motion(Motion::File(Direction::Forward)));

        text_box.resize(Rect::new(0, 0, Area::new(10, 3)));

        assert_eq!(
            text_box.head_position().map(|pos| pos.row),
            Some(2),
            "the margin doesn't push the first line out"
        );
    }
}
