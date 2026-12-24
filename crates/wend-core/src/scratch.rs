use std::{num::NonZeroUsize, ops::Range, sync::Arc};

use crop::Rope;
use wend_syntax::{Grammar, Highlighter, LanguageTag, Loader};
use wend_term::{
    canvas::{Canvas, Element},
    frame::{CellPosition, Rect},
    units,
};
use wend_text::{
    Mode,
    buffer::{Buffer, Change, Changes},
    text::TextEdit,
};
use wend_ui::{Align, Id, Layout, Size, Spec};

use crate::{
    config::{Config, LineNumbers, Target},
    highlighted::Highlighted,
    input::{
        action::{Action, TextBoxAction},
        key::Key,
    },
    text_box::{TextBox, annotations::AnnotationList, hover_box::HoverBox},
};

mod error;
pub use error::{Error, Result};
mod gutter;
use gutter::Gutter;
#[cfg(test)]
mod fuzz;
#[cfg(test)]
pub(crate) mod testing;

const GUTTER: Id = Id::new(1);
const TEXT: Id = Id::new(2);

/// The columns of text a text box is wide at most, for a language that says nothing else.
const MAX_TEXT_WIDTH: u16 = 100;

/// Where the parts of a scratch are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Parts {
    gutter: Rect,
    text: Rect,
}

impl Parts {
    /// Lays out a gutter of `gutter` columns and at most `max_width` columns of text next to it,
    /// the two centered in `rect`.
    fn of(layout: &mut Layout, rect: Rect, gutter: u16, max_width: u16) -> Self {
        layout.clear();
        let area = units::to_units(rect);
        let room = Spec::row().size(Size::Fixed(area.width), Size::Fixed(area.height));
        layout.open(None, room.main(Align::Center));
        // max_width comes from config and can be u16::MAX
        let widest = i32::from(gutter) + i32::from(max_width);
        layout.open(None, Spec::row().size(Size::grow_to(widest), Size::GROW));
        layout.leaf(
            GUTTER,
            Spec::row().size(Size::Fixed(units::of(gutter)), Size::GROW),
        );
        layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
        layout.close();
        layout.close();
        layout.solve(area, &mut ());
        let cells = |id| layout.rect(id).map_or(rect, units::to_cells);
        Self {
            gutter: cells(GUTTER),
            text: cells(TEXT),
        }
    }
}

/// Cached 1-based line and grapheme column for a `(buffer_version, head_byte)` pair.
#[derive(Debug, Clone, Copy)]
struct CursorCache {
    version: u64,
    head: usize,
    line: usize,
    column: usize,
}

/// The surface a document is edited on: a `TextBox` for the text, with the line numbers at its
/// left, both centered in the rect it fills.
///
/// The width of the gutter follows the line count, so after every call that can change the
/// text it fits the text box to what the gutter leaves. `check_invariants` checks it did.
#[derive(Debug, Clone)]
pub struct Scratch {
    text_box: TextBox,
    /// The highlighter of the text shown, which moves with its buffer.
    highlighter: Highlighter,
    rect: Rect,
    gutter: Gutter,
    /// Solved again by every `fit`, its memory reused.
    layout: Layout,
    parts: Parts,
    line_numbers: LineNumbers,
    /// The most columns of text a line has, which the text is centered at.
    max_width: u16,
    /// The columns between tab stops the shown language wants, none for the config's.
    tab_width: Option<NonZeroUsize>,
    /// The columns between tab stops the config says.
    config_tab_width: NonZeroUsize,
    /// Cached `cursor_line_column` so non-cursor events do not re-walk graphemes.
    cursor_cache: Option<CursorCache>,
}

impl Scratch {
    /// Fails when the keys of `config` can't make key trees.
    pub fn new(rect: Rect, config: &Config) -> Result<Self> {
        let mut text_box = TextBox::new(rect, config, Target::Scratch)?;
        text_box.set_searchable(true);
        let mut scratch = Self {
            gutter: Self::gutter_for(&text_box, rect, config.line_numbers),
            text_box,
            highlighter: Highlighter::new(),
            rect,
            layout: Layout::new(),
            // Solved by the `fit` below
            parts: Parts {
                gutter: rect,
                text: rect,
            },
            line_numbers: config.line_numbers,
            max_width: MAX_TEXT_WIDTH,
            tab_width: None,
            config_tab_width: config.text.tab_width,
            cursor_cache: None,
        };
        scratch.fit();
        scratch.check_invariants();
        Ok(scratch)
    }

    #[must_use]
    pub(crate) fn text_box(&self) -> &TextBox {
        &self.text_box
    }

    /// Spare columns to the left of the centered gutter/text block.
    #[must_use]
    pub(crate) fn left_margin(&self) -> u16 {
        self.parts.gutter.col.saturating_sub(self.rect.col)
    }

    /// Spare columns to the right of the centered text block.
    #[must_use]
    pub(crate) fn right_margin(&self) -> u16 {
        (self.rect.col + self.rect.area.cols)
            .saturating_sub(self.parts.text.col + self.parts.text.area.cols)
    }

    pub(crate) fn context_snippet(&self) -> (String, usize, usize) {
        self.text_box.text().context_snippet()
    }

    #[must_use]
    pub fn mode(&self) -> Mode {
        self.text_box.text().mode()
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.text_box.text_mut().set_mode(mode);
    }

    #[must_use]
    pub fn buffer(&self) -> &Buffer {
        self.text_box.text().buffer()
    }

    /// What happened to the shown text since this was last called, see `Buffer::take_changes`.
    pub fn take_changes(&mut self) -> Changes {
        self.text_box.text_mut().take_changes()
    }

    /// Replaces the contents of `out` with pending changes, reusing allocations, see
    /// `Buffer::drain_changes`.
    pub(crate) fn drain_changes<'a>(&mut self, out: &'a mut Vec<Change>) -> Option<&'a [Change]> {
        self.text_box.text_mut().drain_changes(out)
    }

    /// Feeds `key` to the text box's keys, see `TextBox::key_press`.
    ///
    /// The gutter is fitted once the whole chain of actions has run, so an action that is
    /// one of several can still run at the width from before the one that grew the gutter.
    pub fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) {
        // Nothing is under the scratch to take a key it has no use for
        let _ = self.text_box.key_press(key, requests);
        self.fit();
        self.check_invariants();
    }

    /// Does what `action` says to the text, the selection or the mode.
    pub fn perform(&mut self, action: TextBoxAction) {
        self.text_box.perform(action);
        self.fit();
        self.check_invariants();
    }

    /// Makes `edits` to the text, see `TextBox::apply_edits`.
    pub(crate) fn apply_edits(&mut self, edits: &[TextEdit]) {
        self.text_box.text_mut().apply_edits(edits);
        self.fit();
        self.check_invariants();
    }

    /// Replaces what is said of the text, see `TextBox::set_annotations`.
    pub(crate) fn set_annotations(&mut self, list: &mut AnnotationList) {
        self.text_box.set_annotations(list);
        self.check_invariants();
    }

    /// Fills `into` with what is wrong at the cursor, see `TextBox::lend_hover`.
    pub(crate) fn lend_hover(&mut self, into: &mut HoverBox) -> bool {
        self.text_box.lend_hover(into)
    }

    /// Brings a lent box up to date, see `TextBox::refresh_hover`.
    pub(crate) fn refresh_hover(&mut self, into: &mut HoverBox) -> bool {
        self.text_box.refresh_hover(into)
    }

    /// Ends the loan of what is wrong at the cursor, see `TextBox::end_hover`.
    pub(crate) fn end_hover(&mut self) {
        self.text_box.end_hover();
    }

    /// Where the cursor is, and the rect a box next to it stays inside, none when the cursor has
    /// no place.
    pub(crate) fn hover_anchor(&mut self) -> Option<(CellPosition, Rect)> {
        let at = self.text_box.text_mut().cursor_position()?;
        Some((at, self.text_box.text().rect()))
    }

    /// The byte the cursor is on.
    pub(crate) fn head(&self) -> usize {
        self.text_box.text().selection().head()
    }

    /// Whether a combo is waiting for its next key, see `TextBox::is_combo_pending`.
    pub(crate) fn is_combo_pending(&self) -> bool {
        self.text_box.is_combo_pending()
    }

    /// Takes the box next to the cursor away, see `TextBox::set_hover_off`.
    pub(crate) fn set_hover_off(&mut self, is_off: bool) {
        self.text_box.set_hover_off(is_off);
    }

    /// Takes what was saved of the shown text, see `Buffer::saved`.
    pub(crate) fn saved(&mut self, rope: Rope) {
        self.text_box.text_mut().saved(rope);
        self.check_invariants();
    }

    /// The line the head is on and the grapheme of it, both counted from 1.
    #[must_use]
    pub(crate) fn cursor_line_column(&mut self) -> (usize, usize) {
        let version = self.text_box.text().buffer().version();
        let head = self.text_box.text().selection().head();
        if let Some(cached) = self.cursor_cache
            && cached.version == version
            && cached.head == head
        {
            return (cached.line, cached.column);
        }
        let line = self.text_box.text().head_line() + 1;
        let column = self.text_box.text().head_column() + 1;
        self.cursor_cache = Some(CursorCache {
            version,
            head,
            line,
            column,
        });
        (line, column)
    }

    /// Selects `range` of the text, see `TextBox::select_range`.
    pub(crate) fn select_range(&mut self, range: &Range<usize>) {
        self.text_box.text_mut().select_range(range);
        self.fit();
        self.check_invariants();
    }

    /// The bytes the selection covers, see `TextBox::selected_range`.
    pub(crate) fn selected_range(&self) -> Range<usize> {
        self.text_box.text().selected_range()
    }

    /// The bytes of the grapheme the selection starts on.
    pub(crate) fn first_selected(&self) -> Range<usize> {
        self.text_box.text().first_selected()
    }

    /// Puts the cursor on `line`, counted from 1, see `TextBox::go_to_line`.
    pub fn go_to_line(&mut self, line: usize) {
        self.text_box.text_mut().go_to_line(line);
        self.check_invariants();
    }

    /// The language the shown text is written in, whether or not its grammar is loaded yet.
    #[must_use]
    pub fn language(&self) -> Option<&LanguageTag> {
        self.highlighter.language()
    }

    /// The highlighter of the shown text.
    #[must_use]
    pub(crate) fn highlighter(&self) -> &Highlighter {
        &self.highlighter
    }

    /// The shown text box and the highlighter next to it, for what is done to both.
    pub(crate) fn highlighted(&mut self) -> Highlighted<'_> {
        Highlighted::new(&mut self.text_box, &mut self.highlighter)
    }

    /// Sets the language of the shown text, see `Highlighter::set_language`.
    pub fn set_language(&mut self, language: Option<LanguageTag>) {
        self.highlighted().set_language(language);
    }

    /// Gives the shown text `grammar`, see `Highlighter::attach`.
    pub(crate) fn attach(&mut self, grammar: &Arc<Grammar>) {
        self.highlighted().attach(grammar);
    }

    /// Brings the syntax of the shown text up to date with it, see `Highlighter::reparse`.
    pub(crate) fn reparse(&mut self, loader: &mut Loader) -> wend_syntax::Result<()> {
        self.highlighted().reparse(loader)
    }

    /// Takes in the file's new contents, see `TextBox::update`.
    pub fn update(&mut self, bytes: &[u8]) -> Result<()> {
        let result = self.text_box.update(bytes);
        self.fit();
        self.check_invariants();
        Ok(result?)
    }

    /// Shows `new_buffer` from its start, which `new_highlighter` is the highlighter of, and returns
    /// the buffer shown until now and its highlighter.
    pub(crate) fn open_buffer(
        &mut self,
        new_buffer: Buffer,
        new_highlighter: Highlighter,
    ) -> (Buffer, Highlighter) {
        let old = self.highlighted().open(new_buffer, new_highlighter);
        self.cursor_cache = None;
        self.fit();
        self.check_invariants();
        old
    }

    /// Follows the scroll, text and line number settings and the keys of `config` from the
    /// next frame on. A config that fails leaves the scratch as it was.
    pub fn set_config(&mut self, config: &Config) -> Result<()> {
        let result = self.text_box.set_config(config);
        if result.is_ok() {
            self.line_numbers = config.line_numbers;
            self.config_tab_width = config.text.tab_width;
            self.apply_tab_width();
            self.fit();
        }
        self.check_invariants();
        Ok(result?)
    }

    /// Fits the text to the widths of the shown language: the columns it is at most wide and the
    /// columns between tab stops. None keeps the default, which is 100 columns and the config's
    /// tab width.
    pub fn set_layout(&mut self, max_width: Option<u16>, tab_width: Option<NonZeroUsize>) {
        self.max_width = max_width.unwrap_or(MAX_TEXT_WIDTH);
        self.tab_width = tab_width;
        self.apply_tab_width();
        self.fit();
        self.check_invariants();
    }

    /// Gives the text box the tab width the language wants, or the config's.
    fn apply_tab_width(&mut self) {
        self.text_box
            .text_mut()
            .set_tab_width(self.tab_width.unwrap_or(self.config_tab_width));
    }

    /// Moves the scratch to `rect`, which changes nothing when it is already there.
    pub fn resize(&mut self, rect: Rect) {
        self.rect = rect;
        self.fit();
        self.check_invariants();
    }

    /// Returns the rectangle of the frame the scratch is in.
    #[must_use]
    pub(crate) fn rect(&self) -> Rect {
        self.rect
    }

    /// Fits the text box to the part of the scratch the gutter leaves for it.
    fn fit(&mut self) {
        self.gutter = Self::gutter_for(&self.text_box, self.rect, self.line_numbers);
        self.parts = Parts::of(
            &mut self.layout,
            self.rect,
            self.gutter.width(),
            self.max_width,
        );
        self.text_box.text_mut().resize(self.parts.text);
    }

    /// Returns the gutter `text_box` needs in a scratch at `rect`.
    fn gutter_for(text_box: &TextBox, rect: Rect, line_numbers: LineNumbers) -> Gutter {
        // The cursor can sit on the empty line after a final line break, which the rope does
        // not count, so the last line number is one more
        let line_count = text_box.text().buffer().rope().line_len() + 1;
        Gutter::new(
            line_count.max(rect.area.height()),
            rect.area.cols,
            line_numbers,
        )
    }

    /// Returns where the head is in the frame, none if the area is empty, see
    /// `TextBox::cursor_position`.
    pub fn cursor_position(&mut self) -> Option<CellPosition> {
        self.text_box.text_mut().cursor_position()
    }

    /// Checks the rules every public function has to leave the scratch in, and the ones of the
    /// text box it holds. Debug builds only.
    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        self.text_box.check_invariants();
        self.highlighter
            .check_follows(self.text_box.text().buffer());
        assert_eq!(
            self.text_box.text().rect(),
            self.parts.text,
            "fit gives the text box what the gutter leaves"
        );
        assert_eq!(
            self.parts,
            Parts::of(
                &mut Layout::new(),
                self.rect,
                self.gutter.width(),
                self.max_width
            ),
            "fit lays the parts out again after whatever moves them"
        );
        assert_eq!(
            self.gutter.width(),
            Self::gutter_for(&self.text_box, self.rect, self.line_numbers).width(),
            "fit makes the gutter as wide as the line count needs"
        );
    }
}

impl Scratch {
    /// Whether what it shows changed since it was last drawn.
    pub(crate) fn is_dirty(&self) -> bool {
        self.text_box.is_dirty()
    }

    /// Says what it shows is drawn, for a draw that covers it.
    pub(crate) fn mark_drawn(&mut self) {
        self.text_box.text_mut().mark_drawn();
    }

    /// Writes the gutter and the text into its rect of `canvas`, and puts the cursor where the
    /// head is.
    pub(crate) fn render(&mut self, canvas: &mut Canvas<'_>) {
        let rect = self.rect;
        let text = self.parts.text;
        let mut canvas = canvas.clipped(rect);
        let highlighter = &mut self.highlighter;
        canvas.child(
            &mut self.text_box.painted(|text| highlighter.push(text)),
            text,
        );
        let head = self
            .text_box
            .text()
            .head_row_and_line()
            .map(|(row, line)| gutter::Head { row, line });
        self.gutter.render(
            &mut canvas,
            self.parts.gutter,
            self.text_box.text().rows_with_text(),
            head,
        );
    }
}

#[cfg(test)]
mod tests {
    use wend_syntax::Highlighter;
    use wend_term::{
        frame::{Area, CellPosition, Frame},
        number,
        theme::Theme,
    };
    use wend_text::{
        TextAction, buffer,
        buffer::Buffer,
        text,
        text::{Direction, Motion},
    };

    use super::*;
    use crate::{
        input::key::{Key, KeyCode},
        text_box,
    };

    #[test]
    fn an_update_with_bytes_that_are_not_text_is_an_error_that_names_where_it_came_from() {
        let mut scratch = scratch("abcd", 20, 2);

        let result = scratch.update(b"caf\xe9");

        assert!(
            matches!(
                result,
                Err(Error::TextBox(text_box::Error::Text(text::Error::Buffer(
                    buffer::Error::InvalidUtf8
                ))))
            ),
            "got {result:?}"
        );
        assert_eq!(scratch.buffer().rope().to_string(), "abcd");
    }

    /// A scratch whose text is `cols` columns wide, with the gutter on top of that.
    fn scratch(text: &str, cols: u16, rows: u16) -> Scratch {
        // Wide enough that the gutter takes what it wants, whatever `cols` is
        let mut scratch = Scratch::new(
            Rect::new(0, 0, Area::new(cols + 100, rows)),
            &Config::default(),
        )
        .unwrap();
        scratch.open_buffer(Buffer::from(text), Highlighter::new());
        let gutter = scratch.gutter.width();
        scratch.resize(Rect::new(0, 0, Area::new(cols + gutter, rows)));
        scratch
    }

    /// Renders the scratch into a frame that is exactly as big as it is.
    fn rendered(scratch: &mut Scratch) -> Frame {
        let mut frame = Frame::new(scratch.rect.area, None);
        scratch.render(&mut Canvas::root(&mut frame, &Theme::PLAIN));
        frame
    }

    /// What the gutter shows on `row` of `frame`.
    fn gutter_text(scratch: &Scratch, frame: &Frame, row: u16) -> String {
        frame.row(row)[..usize::from(scratch.gutter.width())]
            .iter()
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect()
    }

    #[test]
    fn a_config_sets_the_gutter() {
        let mut scratch = scratch("x", 20, 5);
        let gutter = scratch.gutter.width();

        let mut config = Config::default();
        config.line_numbers.min_digits = 5;
        scratch.set_config(&config).unwrap();

        assert_eq!(
            scratch.gutter.width(),
            gutter + 2,
            "the numbers make room for two more digits"
        );
    }

    #[test]
    fn rows_are_numbered_by_their_distance_from_the_cursor() {
        let mut scratch = scratch(&"x\n".repeat(20), 20, 12);
        for _ in 0..5 {
            scratch.perform(TextBoxAction::Text(TextAction::Motion(Motion::Vertical(
                Direction::Forward,
            ))));
        }

        let frame = rendered(&mut scratch);

        let shown: Vec<_> = (0..12)
            .map(|row| gutter_text(&scratch, &frame, row))
            .collect();
        assert_eq!(
            shown,
            [
                "  5 ", "  4 ", "  3 ", "  2 ", "  1 ", "  6 ", "  1 ", "  2 ", "  3 ", "  4 ",
                "  5 ", "  6 "
            ],
            "the cursor is on row 5 of line 6, and the rest count rows away from it"
        );
    }

    #[test]
    fn wrapped_rows_count_like_any_other_row() {
        let mut scratch = scratch("aaaaaaaa\nb", 4, 8);

        let frame = rendered(&mut scratch);

        let rows_with_text = scratch.text_box.text().rows_with_text();
        assert!(rows_with_text > 2, "the first line wraps");
        for row in 1..rows_with_text {
            assert_eq!(
                gutter_text(&scratch, &frame, number::exact(row)),
                format!("{row:>3} "),
                "row {row} is {row} motions below the cursor, wrapped or not"
            );
        }
    }

    #[test]
    fn the_rows_below_the_end_of_the_file_have_no_number() {
        let mut scratch = scratch("a\nb", 20, 6);

        let frame = rendered(&mut scratch);

        assert_eq!(
            gutter_text(&scratch, &frame, 0),
            "  1 ",
            "the cursor's line"
        );
        assert_eq!(gutter_text(&scratch, &frame, 1), "  1 ", "one row down");
        for row in 2..6 {
            assert_eq!(
                gutter_text(&scratch, &frame, row),
                "    ",
                "you can't move onto row {row}, so it has no number"
            );
        }
    }

    #[test]
    fn the_terminal_cursor_sits_in_the_text_and_not_the_gutter() {
        let mut scratch = scratch("abc", 20, 3);
        let gutter = scratch.gutter.width();

        assert_eq!(
            scratch.cursor_position(),
            Some(CellPosition::new(gutter, 0)),
            "right of the gutter"
        );
        scratch.perform(TextBoxAction::Text(TextAction::Motion(Motion::Horizontal(
            Direction::Forward,
        ))));
        assert_eq!(
            scratch.cursor_position(),
            Some(CellPosition::new(gutter + 1, 0)),
            "one grapheme in"
        );
    }

    #[test]
    fn the_gutter_widens_past_999_lines_and_the_text_gives_up_a_column() {
        let mut scratch = scratch(&"a\n".repeat(998), 20, 5);
        assert_eq!(scratch.gutter.width(), 4, "999 lines fit three digits");
        assert_eq!(scratch.parts.text.area.cols, 20);

        scratch.perform(TextBoxAction::Text(TextAction::OpenLine));

        assert_eq!(scratch.gutter.width(), 5, "1000 lines need a fourth digit");
        assert_eq!(
            scratch.parts.text.area.cols, 19,
            "the text gave up a column"
        );
    }

    #[test]
    fn a_key_chain_that_grows_the_gutter_leaves_the_text_box_fitted() {
        let mut scratch = scratch(&"a\n".repeat(998), 20, 5);
        let mut requests = vec![];

        // Opens a line and goes into insert mode, which are two actions of one key press
        scratch.key_press(Key::new(KeyCode::Char('o')), &mut requests);

        assert_eq!(scratch.mode(), Mode::Insert, "the whole chain ran");
        assert_eq!(scratch.gutter.width(), 5, "1000 lines need a fourth digit");
        assert_eq!(
            scratch.text_box.text().rect(),
            scratch.parts.text,
            "and the text fits"
        );
    }

    #[test]
    fn a_scratch_too_narrow_for_its_gutter_still_keeps_half_for_the_text() {
        let mut scratch =
            Scratch::new(Rect::new(0, 0, Area::new(6, 3)), &Config::default()).unwrap();
        scratch.open_buffer(Buffer::from("abc"), Highlighter::new());

        assert_eq!(scratch.gutter.width(), 3, "half of 6, not the 4 it wants");
        assert_eq!(scratch.parts.text.area.cols, 3);
        assert!(scratch.cursor_position().is_some());
    }

    #[test]
    fn the_text_is_at_most_the_max_text_width_and_centered_in_a_wider_scratch() {
        let scratch = scratch("abc", 200, 3);

        assert_eq!(
            scratch.parts.text.area.cols, MAX_TEXT_WIDTH,
            "the text stops at the max text width"
        );
        assert_eq!(
            scratch.parts.gutter.col,
            (scratch.rect.area.cols - scratch.gutter.width() - MAX_TEXT_WIDTH) / 2,
            "the gutter and the text share the space around them evenly"
        );
    }

    #[test]
    fn max_width_at_u16_max_does_not_overflow() {
        let mut scratch = scratch("abc", 80, 5);
        scratch.set_layout(Some(u16::MAX), None);

        assert_eq!(
            (scratch.parts.gutter.col, scratch.parts.text.area.cols),
            (0, scratch.rect.area.cols - scratch.gutter.width()),
            "a max width wider than the screen fills the scratch without overflowing"
        );
    }

    #[test]
    fn cursor_line_column_cache_stays_accurate_across_moves_edits_and_buffer_swaps() {
        let mut scratch = scratch("abc\ndef", 80, 5);
        assert_eq!(scratch.cursor_line_column(), (1, 1));
        scratch.select_range(&(5..6));
        assert_eq!(scratch.cursor_line_column(), (2, 2));
        // Repeated read hits cache
        assert_eq!(scratch.cursor_line_column(), (2, 2));
        // Edit at same head byte bumps version and invalidates cache
        scratch.perform(TextBoxAction::Text(TextAction::Insert('x')));
        assert_eq!(scratch.cursor_line_column(), (2, 3));
        // Swapping to another buffer resets cache even when version/head collide
        scratch.open_buffer(Buffer::from("one\ntwo"), Highlighter::new());
        assert_eq!(scratch.cursor_line_column(), (1, 1));
    }
}
