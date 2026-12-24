//! Reusable `TextBox`-backed UI building blocks shared across overlays and surfaces:
//! - [`SidePanel`]: docked margin panel (border, colored title pill, bottom-border keybind hint)
//!   shared by the left `Progress` and right `Inbox` sidebars across `Harness` and `Scratch`.
//! - [`ListPicker`]: read-only selectable `TextBox` list with insert-mode clamping.
//! - [`PromptChoices`]: frozen header `TextBox` over a divider and selectable [`ListPicker`],
//!   shared by `TrustOverlay` and `PermissionOverlay`.
//! - [`PreviewPane`]: pairs a left-hand browser with a right-hand syntax/Markdown preview
//!   (`Tab` to toggle focus, narrow-screen fallback, and context snippet extraction for `<leader>q`).
//! - Shared tree-guide and task-badge formatting helpers.

use az::SaturatingAs;
use wend_harness::{TaskRecord, TaskStatus};
use wend_syntax::Highlighter;
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::{Mode, buffer::Buffer};
use wend_ui::Handled;
use wend_widgets::{divider, outline};

use crate::{
    config::{Config, Target},
    highlighted::Highlighted,
    input::{
        action::Action,
        key::{Key, KeyCode},
    },
    overlay,
    overlay::Result,
    text_box::{StyledText, TextBox},
};

/// Minimum spare margin columns required to dock a [`SidePanel`].
pub(crate) const SIDEBAR_MIN_MARGIN: u16 = 24;
const SIDEBAR_MIN_ROWS: u16 = 8;

/// Which side of the centered column a [`SidePanel`] docks into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

/// Reusable docked margin panel with identical border, top-border title pill, and bottom-border
/// keybind hint chrome across `Progress` and `Inbox` sidebars.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SidePanel<'a> {
    side: Side,
    title: &'a str,
    title_color: Tag,
    footer_hint: Option<&'a str>,
}

impl<'a> SidePanel<'a> {
    #[must_use]
    pub(crate) const fn new(
        side: Side,
        title: &'a str,
        title_color: Tag,
        footer_hint: Option<&'a str>,
    ) -> Self {
        Self {
            side,
            title,
            title_color,
            footer_hint,
        }
    }

    /// Draws the panel frame into the spare margin on `self.side` and returns its inner content
    /// rect, or `None` when the margin or height is too narrow to dock.
    pub(crate) fn draw(&self, area: Rect, margin: u16, canvas: &mut Canvas<'_>) -> Option<Rect> {
        if margin < SIDEBAR_MIN_MARGIN || area.area.rows < SIDEBAR_MIN_ROWS {
            return None;
        }
        let width = margin - 2;
        let col = match self.side {
            Side::Left => area.col.saturating_add(1),
            Side::Right => area
                .col
                .saturating_add(area.area.cols)
                .saturating_sub(margin)
                .saturating_add(1),
        };
        let rect = Rect::new(col, area.row, Area::new(width, area.area.rows));
        outline::draw_outline(rect, Tag::Border, canvas);
        overlay::draw_window_chrome_colored(
            rect,
            self.title,
            self.title_color,
            self.footer_hint,
            canvas,
        );
        let content = rect.inset(1);
        (content.area.cols > 0 && content.area.rows > 0).then_some(content)
    }
}

/// Reusable read-only selectable `TextBox` list that never enters insert mode.
///
/// After every public call `text_box` is read-only and never in insert mode. `check_invariants`
/// checks it.
#[derive(Debug)]
pub(crate) struct ListPicker {
    text_box: TextBox,
}

impl ListPicker {
    pub(crate) fn new(config: &Config, target: Target, searchable: bool) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut text_box = TextBox::new(empty, config, target)?;
        text_box.text_mut().set_read_only(true);
        text_box.set_searchable(searchable);
        text_box.text_mut().set_growable();
        let picker = Self { text_box };
        picker.check_invariants();
        Ok(picker)
    }

    pub(crate) fn set_styled(&mut self, styled: &mut StyledText) {
        styled.apply(&mut self.text_box);
        self.text_box.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
    }

    pub(crate) fn set_text(&mut self, text: &str) {
        drop(self.text_box.open_buffer(Buffer::from(text)));
        self.text_box.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
    }

    #[must_use]
    pub(crate) fn head_line(&self) -> usize {
        self.text_box.text().head_line()
    }

    #[must_use]
    pub(crate) fn mode(&self) -> Mode {
        self.text_box.text().mode()
    }

    /// Whether a combo is waiting for its next key.
    #[must_use]
    pub(crate) fn is_combo_pending(&self) -> bool {
        self.text_box.is_combo_pending()
    }

    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Handled {
        let handled = self.text_box.key_press(key, requests);
        if self.text_box.text().mode() == Mode::Insert {
            self.text_box.text_mut().set_mode(Mode::Normal);
        }
        self.check_invariants();
        handled
    }

    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        self.text_box.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.text_box.check_invariants();
        assert!(
            self.text_box.text().is_read_only(),
            "list picker is read-only"
        );
        assert!(
            self.text_box.text().mode() != Mode::Insert,
            "list picker never enters insert mode"
        );
    }
}

impl Element for ListPicker {
    fn is_dirty(&self) -> bool {
        self.text_box.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.text_box.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        canvas.child(&mut self.text_box, rect);
    }
}

/// Reusable frozen prompt header over a divider and selectable [`ListPicker`], shared by
/// confirmation/choice overlays such as `TrustOverlay` and `PermissionOverlay`.
///
/// After every public call both `header` and `choices` are read-only and never in insert mode.
/// `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct PromptChoices {
    header: TextBox,
    choices: ListPicker,
    max_header_rows: u16,
}

impl PromptChoices {
    pub(crate) fn new(config: &Config, target: Target, max_header_rows: u16) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut header = TextBox::new(empty, config, Target::TextBox)?;
        header.text_mut().set_read_only(true);
        header.set_frozen(true);
        header.text_mut().set_growable();
        let choices = ListPicker::new(config, target, false)?;
        let widget = Self {
            header,
            choices,
            max_header_rows: max_header_rows.max(1),
        };
        widget.check_invariants();
        Ok(widget)
    }

    pub(crate) fn set_header_styled(&mut self, styled: &mut StyledText) {
        styled.apply(&mut self.header);
        self.header.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
    }

    pub(crate) fn set_header_text(&mut self, text: &str) {
        drop(self.header.open_buffer(Buffer::from(text)));
        self.header.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
    }

    pub(crate) fn set_choices_styled(&mut self, styled: &mut StyledText) {
        self.choices.set_styled(styled);
        self.check_invariants();
    }

    pub(crate) fn set_choices_text(&mut self, text: &str) {
        self.choices.set_text(text);
        self.check_invariants();
    }

    #[must_use]
    pub(crate) fn head_line(&self) -> usize {
        self.choices.head_line()
    }

    #[must_use]
    pub(crate) fn mode(&self) -> Mode {
        self.choices.mode()
    }

    /// Whether a combo of the choices is waiting for its next key.
    #[must_use]
    pub(crate) fn is_combo_pending(&self) -> bool {
        self.choices.is_combo_pending()
    }

    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Handled {
        let handled = self.choices.key_press(key, requests);
        self.check_invariants();
        handled
    }

    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        self.header.set_config(config)?;
        self.choices.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.header.check_invariants();
        self.choices.check_invariants();
        assert!(
            self.header.text().is_read_only(),
            "prompt header is read-only"
        );
        assert!(
            self.header.text().mode() != Mode::Insert,
            "prompt header never enters insert mode"
        );
    }
}

impl Element for PromptChoices {
    fn is_dirty(&self) -> bool {
        self.header.is_dirty() || self.choices.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let header_rows = self.header.rows(cols, self.max_header_rows).max(1);
        let rest = max.saturating_sub(header_rows.saturating_add(1));
        let choices_rows = self.choices.rows(cols, rest).max(1);
        header_rows
            .saturating_add(1)
            .saturating_add(choices_rows)
            .min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let max_header = rect.area.rows.saturating_sub(2).min(self.max_header_rows);
        let header_rows = self.header.rows(rect.area.cols, max_header.max(1)).max(1);
        let (top, below) = rect.split_top(header_rows);
        let (line, bottom) = below.split_top(1);
        canvas.child(&mut self.header, top);
        divider::draw(line, canvas);
        canvas.child(&mut self.choices, bottom);
    }
}

/// Two-window split constants matching `SearchOverlay`'s exact geometry.
const WIDTH_SINGLE: u32 = 60;
const WIDTH_WITH_PREVIEW: u32 = 40;
const WIDTH_BOTH: u32 = 92;
const HEIGHT_PERCENT: u32 = 80;
const SHORTEST_ROWS: u16 = 12;
const PREVIEW_FROM_COLS: u16 = 120;

/// Selected text and location captured from a focused preview pane or editor surface for
/// `<leader>q` quick notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewContext {
    pub(crate) source: Box<str>,
    pub(crate) snippet: Box<str>,
    pub(crate) start_line: usize,
    pub(crate) end_line: usize,
}

/// Which pane of a [`PreviewPane`] currently receives keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SplitFocus {
    Left,
    Preview,
}

/// Reusable right-hand read-only preview pane (`TextBox`) paired with a left-hand browser.
///
/// After every public call `text_box` is read-only and never in insert mode.
/// The box is private and the text is swapped only with its highlighter beside it (`set_text`,
/// `set_styled` and what [`highlighted`](Self::highlighted) gives), so the two stay a pair.
#[derive(Debug)]
pub(crate) struct PreviewPane {
    text_box: TextBox,
    /// The highlighter of the text shown, which a file shown with `set_text` is dressed with.
    highlighter: Highlighter,
    focus: SplitFocus,
    source_label: Option<Box<str>>,
}

impl PreviewPane {
    pub(crate) fn new(config: &Config, placeholder: &str) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut text_box = TextBox::new(empty, config, Target::TextBox)?;
        text_box.text_mut().set_read_only(true);
        text_box.set_searchable(true);
        text_box.set_frozen(true);
        drop(text_box.open_buffer(Buffer::from(placeholder)));

        let pane = Self {
            text_box,
            highlighter: Highlighter::new(),
            focus: SplitFocus::Left,
            source_label: None,
        };
        pane.check_invariants();
        Ok(pane)
    }

    #[must_use]
    pub(crate) fn focus(&self) -> SplitFocus {
        self.focus
    }

    pub(crate) fn set_focus(&mut self, focus: SplitFocus) {
        self.focus = focus;
        self.text_box.set_frozen(focus != SplitFocus::Preview);
        self.text_box.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
    }

    pub(crate) fn toggle_focus(&mut self) {
        let next = match self.focus {
            SplitFocus::Left => SplitFocus::Preview,
            SplitFocus::Preview => SplitFocus::Left,
        };
        self.set_focus(next);
    }

    pub(crate) fn set_text(&mut self, source_label: &str, text: &str) {
        self.source_label = (!source_label.is_empty()).then(|| Box::from(source_label));
        drop(
            self.highlighted()
                .open(Buffer::from(text), Highlighter::new()),
        );
        self.text_box.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
    }

    pub(crate) fn set_styled(&mut self, source_label: &str, styled: &mut StyledText) {
        self.source_label = (!source_label.is_empty()).then(|| Box::from(source_label));
        styled.apply(&mut self.text_box);
        // The text is another, which the highlighter of the one before is of no use for
        self.highlighter = Highlighter::new();
        self.check_invariants();
    }

    /// The box and the highlighter next to it, for the editor to dress with the language of the
    /// text.
    pub(crate) fn highlighted(&mut self) -> Highlighted<'_> {
        Highlighted::new(&mut self.text_box, &mut self.highlighter)
    }

    /// Returns the selected context when the preview pane is focused, enabling `<leader>q` quick
    /// notes directly from inside any preview.
    #[must_use]
    pub(crate) fn focused_context(&self) -> Option<PreviewContext> {
        if self.focus != SplitFocus::Preview {
            return None;
        }
        let (snippet, start_line, end_line) = self.text_box.text().context_snippet();
        let source = self
            .source_label
            .clone()
            .unwrap_or_else(|| "[preview]".into());
        Some(PreviewContext {
            source,
            snippet: snippet.into(),
            start_line,
            end_line,
        })
    }

    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Handled {
        if key.code == KeyCode::Tab && !key.modifiers.control && !key.modifiers.alt {
            self.toggle_focus();
            return Handled::Consumed;
        }
        let handled = self.text_box.key_press(key, requests);
        if self.text_box.text().mode() == Mode::Insert {
            self.text_box.text_mut().set_mode(Mode::Normal);
        }
        self.check_invariants();
        handled
    }

    pub(crate) fn close_find(&mut self) {
        self.text_box.close_find();
        self.check_invariants();
    }

    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        self.text_box.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    #[must_use]
    pub(crate) fn is_dirty(&self) -> bool {
        self.text_box.is_dirty()
    }

    /// Renders `left` and this preview as two separate bordered floating windows matching
    /// `SearchOverlay`'s exact layout: side by side on terminals `>= 120` columns wide, or a
    /// single centered window on narrower terminals.
    pub(crate) fn render_two_windows(
        &mut self,
        bounds: Rect,
        left_title: &str,
        footer_hint: Option<&str>,
        left: &mut impl Element,
        canvas: &mut Canvas<'_>,
    ) {
        let highlighter = &mut self.highlighter;
        let rows = (u32::from(bounds.area.rows) * HEIGHT_PERCENT / 100)
            .saturating_as::<u16>()
            .max(SHORTEST_ROWS)
            .min(bounds.area.rows);
        let top = bounds
            .row
            .saturating_add(bounds.area.rows.saturating_sub(rows) / 2);

        let columns_for =
            |percent: u32| -> u16 { (u32::from(bounds.area.cols) * percent / 100).saturating_as() };

        if bounds.area.cols < PREVIEW_FROM_COLS {
            let width = columns_for(WIDTH_SINGLE).max(20).min(bounds.area.cols);
            let col = bounds
                .col
                .saturating_add(bounds.area.cols.saturating_sub(width) / 2);
            let win = Rect::new(col, top, Area::new(width, rows));
            outline::draw_outline(win, Tag::Info, canvas);
            overlay::draw_window_chrome(win, left_title, footer_hint, canvas);
            canvas.child(left, win.inset(1));
            // Clear the hidden preview's dirty flag so narrow terminals don't redraw-loop.
            canvas.child(
                &mut self.text_box.painted(|text| highlighter.push(text)),
                Rect::new(0, 0, Area::new(0, 0)),
            );
            return;
        }

        let left_width = columns_for(WIDTH_WITH_PREVIEW);
        let both_width = columns_for(WIDTH_BOTH);
        let left_col = bounds
            .col
            .saturating_add(bounds.area.cols.saturating_sub(both_width) / 2);
        let right_col = left_col.saturating_add(left_width).saturating_add(1);
        let right_width = left_col
            .saturating_add(both_width)
            .saturating_sub(right_col);

        let left_win = Rect::new(left_col, top, Area::new(left_width, rows));
        let right_win = Rect::new(right_col, top, Area::new(right_width, rows));

        let left_border = if self.focus == SplitFocus::Left {
            Tag::Info
        } else {
            Tag::Border
        };
        let right_border = if self.focus == SplitFocus::Preview {
            Tag::Info
        } else {
            Tag::Border
        };

        outline::draw_outline(left_win, left_border, canvas);
        overlay::draw_window_chrome(left_win, left_title, footer_hint, canvas);
        canvas.child(left, left_win.inset(1));

        outline::draw_outline(right_win, right_border, canvas);
        let preview_title = self.source_label.as_deref().unwrap_or("Preview");
        overlay::draw_window_chrome(right_win, preview_title, None, canvas);
        canvas.child(
            &mut self.text_box.painted(|text| highlighter.push(text)),
            right_win.inset(1),
        );
    }

    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.text_box.check_invariants();
        self.highlighter
            .check_follows(self.text_box.text().buffer());
        assert!(
            self.text_box.text().is_read_only(),
            "preview pane is read-only"
        );
        assert!(
            self.text_box.text().mode() != Mode::Insert,
            "preview pane never enters insert mode"
        );
    }
}

/// Appends box-drawing tree guides (`│  `, `   `, `├─ `, `└─ `) to `styled`.
pub(super) fn write_tree_guides(guides: &[bool], is_last: bool, styled: &mut StyledText) {
    for &has_more in guides {
        let bar = if has_more { "│  " } else { "   " };
        styled.push_styled(bar, Tag::Border);
    }
    if !guides.is_empty() {
        let branch = if is_last { "└─ " } else { "├─ " };
        styled.push_styled(branch, Tag::Border);
    }
}

/// Computes the child guide stack from the current `guides` and whether this node is the last
/// sibling.
pub(super) fn next_guide_stack(guides: &[bool], is_last: bool) -> Vec<bool> {
    let mut next = guides.to_vec();
    next.push(!guides.is_empty() && !is_last);
    next
}

/// Status badge text and semantic color shared by the Task Explorer and Progress Overview.
pub(super) fn task_badge(task: &TaskRecord, all: &[TaskRecord]) -> (&'static str, Tag) {
    match task.status {
        TaskStatus::Draft => ("Draft", Tag::LineNumber),
        TaskStatus::Ready => ("Ready", Tag::Info),
        TaskStatus::Approved if wend_harness::can_dispatch(task, all) => {
            ("Approved", Tag::DiffAdded)
        }
        TaskStatus::Approved => ("Blocked", Tag::Warning),
        TaskStatus::Running => ("Running", Tag::Info),
        TaskStatus::InReview => ("Review", Tag::Warning),
        TaskStatus::NeedsSplit => ("Split", Tag::Error),
        TaskStatus::Done => ("Done", Tag::DiffAdded),
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_pane_toggles_focus_and_captures_context() {
        let config = Config::default();
        let mut pane = PreviewPane::new(&config, "placeholder").unwrap();
        assert_eq!(pane.focus(), SplitFocus::Left);
        assert!(pane.focused_context().is_none());

        pane.set_text("src/lib.rs", "fn main() {}\n");
        pane.toggle_focus();
        assert_eq!(pane.focus(), SplitFocus::Preview);

        let context = pane.focused_context().expect("focused preview has context");
        assert_eq!(&*context.source, "src/lib.rs");
        assert!(context.snippet.contains("fn main()"));
    }
}
