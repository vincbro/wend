use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::{
    Mode,
    buffer::Buffer,
    text::{Paint, PaintSource},
};
use wend_ui::Handled;
use wend_widgets::{
    divider,
    window::{Fitted, Shape},
};

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, ActionsAction, OverlayAction, OverlayKind},
        key::Key,
    },
    output::Output,
    text_box::TextBox,
};

#[cfg(test)]
mod fuzz;

/// The most rows the list takes, so the preview keeps some of the window.
const LIST_ROWS: u16 = 8;

/// The tallest the window gets, its border included.
const MAX_HEIGHT: u16 = 28;

/// How wide the window is, in percent of the editor.
const WIDTH: u8 = 80;

/// A window of what a language server offers to do, one action to a line, over a preview of what
/// the one the cursor is on would change. Picking an entry closes it, for the editor to do what
/// it says. The editor says what is in it. It answers to `[keys.actions.<mode>]`.
///
/// After every public call both boxes are read-only, the list is not in insert mode, there is a
/// preview for each line of the list and the preview shown is the one of the line the cursor is
/// on. `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct ActionsOverlay {
    list: TextBox,
    preview: TextBox,
    /// What the preview says of each entry, in the order of the lines of the list.
    previews: Box<[Box<str>]>,
    /// Scratch space for `show_preview`, kept so that its memory is reused.
    paints: Vec<Paint>,
    /// The entry the preview shows, which is the one the list's cursor was on at the last key.
    shown: Option<usize>,
    /// What was picked and not yet taken.
    wanted: Option<usize>,
}

impl ActionsOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let target = Target::Overlay(OverlayKind::Actions);
        let area = Rect::new(0, 0, Area::new(0, 0));
        let mut list = TextBox::new(area, config, target)?;
        list.text_mut().set_read_only(true);
        list.set_searchable(true);
        list.text_mut().set_growable();
        let mut preview = TextBox::new(area, config, target)?;
        let text = preview.text_mut();
        text.set_read_only(true);
        text.set_growable();
        preview.set_frozen(true);
        Ok(Self {
            list,
            preview,
            previews: Box::default(),
            paints: Vec::new(),
            shown: None,
            wanted: None,
        })
    }

    /// Starts over, empty until `fill`.
    pub(crate) fn open(&mut self) {
        self.previews = Box::default();
        self.shown = None;
        self.wanted = None;
        drop(self.list.open_buffer(Buffer::new()));
        drop(self.preview.open_buffer(Buffer::new()));
        self.list.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
    }

    /// Makes the window list `titles`, one to a line, with `previews` for them in the same order.
    /// The cursor starts on the first.
    pub(crate) fn fill(&mut self, titles: &str, paints: &[Paint], previews: Box<[Box<str>]>) {
        self.previews = previews;
        // Titles are UTF-8 and short of what a buffer holds, so they are never refused
        let text = self.list.text_mut();
        text.update(titles.as_bytes())
            .expect("the titles of the actions fit a buffer");
        self.paints.clear();
        self.paints.extend_from_slice(paints);
        text.set_paints(PaintSource::Tint, &mut self.paints);
        text.go_to_line(1);
        self.show_preview();
        self.check_invariants();
    }

    /// What was picked, once for each pick, as the number of the line in the list.
    pub(crate) fn take_wanted(&mut self) -> Option<usize> {
        self.wanted.take()
    }

    /// Makes the preview say what the entry the list's cursor is on would do.
    fn show_preview(&mut self) {
        let at = self
            .list
            .text()
            .head_line()
            .min(self.previews.len().saturating_sub(1));
        let text = self.previews.get(at).map_or("", |text| &**text);
        self.shown = (!self.previews.is_empty()).then_some(at);
        self.preview
            .text_mut()
            .update(text.as_bytes())
            .expect("a preview of what fits a buffer fits one");
        diff_paints(text, &mut self.paints);
        self.preview
            .text_mut()
            .set_paints(PaintSource::Tint, &mut self.paints);
    }
}

/// Replaces `paints` with how each line of `preview` is drawn: the lines taken away, the lines put
/// in, and the ones that say where.
pub(crate) fn diff_paints(preview: &str, paints: &mut Vec<Paint>) {
    paints.clear();
    extend_diff_paints(preview, 0, paints);
}

/// Appends how each line of `preview` is drawn to `paints`, with every range shifted by `offset`.
pub(crate) fn extend_diff_paints(preview: &str, offset: usize, paints: &mut Vec<Paint>) {
    let mut start = offset;
    for line in preview.split('\n') {
        let content = match line.chars().next() {
            Some('-') => Some(Tag::DiffRemoved),
            Some('+') => Some(Tag::DiffAdded),
            Some('@') => Some(Tag::DiffHunk),
            _ => None,
        };
        if let Some(content) = content {
            paints.push(Paint {
                range: start..start + line.len(),
                tag: content,
            });
        }
        start += line.len() + 1;
    }
}

impl Overlay for ActionsOverlay {
    fn title(&self) -> &'static str {
        "Code Actions"
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some("Enter apply · Esc close")
    }
    /// Feeds `key` to the list and leaves the editor's requests in `requests`, which this clears
    /// first. A pick is kept for `take_wanted` and asks for the window to be closed.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.list.key_press(key, requests);
        // The titles are the server's, so there is nothing to type
        if self.list.text().mode() == Mode::Insert {
            self.list.text_mut().set_mode(Mode::Normal);
        }
        let pick = Action::Overlay(OverlayAction::Actions(ActionsAction::Pick));
        if requests.contains(&pick) {
            requests.retain(|action| *action != pick);
            self.wanted = self.shown;
            self.check_invariants();
            return Ok(Handled::Close);
        }
        if self.shown != Some(self.list.text().head_line()) {
            self.show_preview();
        }
        self.check_invariants();
        Ok(handled)
    }

    fn close(&mut self) -> Option<Output> {
        self.list.close_find();
        None
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.preview.set_config(config)?;
        Ok(self.list.set_config(config)?)
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Content(Fitted {
            cols: WIDTH,
            rows: MAX_HEIGHT,
        }))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.list.check_invariants();
        self.preview.check_invariants();
        assert!(
            self.list.text().is_read_only() && self.preview.text().is_read_only(),
            "the actions are the server's"
        );
        assert!(
            self.list.text().mode() != Mode::Insert,
            "key_press takes the box out of insert mode"
        );
        let lines = self.list.text().buffer().rope().line_len();
        assert!(
            self.previews.is_empty() || self.previews.len() == lines,
            "there is a preview for every action listed"
        );
        assert!(
            self.shown.is_none_or(|at| at < self.previews.len()),
            "the preview shown is of an entry there is"
        );
    }
}

impl Element for ActionsOverlay {
    fn is_dirty(&self) -> bool {
        self.list.is_dirty() || self.preview.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let list = self.list.rows(cols, max.min(LIST_ROWS));
        let room = max.saturating_sub(list + 1);
        let preview = self.preview.rows(cols, room);
        (list + 1 + preview).min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let list = self.list.rows(rect.area.cols, LIST_ROWS);
        let (top, below) = rect.split_top(list);
        let (line, bottom) = below.split_top(1);
        divider::draw(line, canvas);
        canvas.child(&mut self.list, top);
        canvas.child(&mut self.preview, bottom);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_is_tinted_by_what_its_lines_say() {
        let text = "@@ line 2\n-old\n+new\nwend can't";
        let mut paints = Vec::new();
        diff_paints(text, &mut paints);
        let words: Vec<_> = paints
            .iter()
            .map(|paint| (&text[paint.range.clone()], paint.tag))
            .collect();
        assert_eq!(
            words,
            [
                ("@@ line 2", Tag::DiffHunk),
                ("-old", Tag::DiffRemoved),
                ("+new", Tag::DiffAdded),
            ]
        );
    }
}
