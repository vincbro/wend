use std::ops::Range;

use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
};
use wend_text::{Mode, buffer::Buffer};
use wend_ui::Handled;
use wend_widgets::window::{Fitted, Shape};

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, DiagnosticsAction, OverlayAction, OverlayKind},
        key::Key,
    },
    output::Output,
    text_box::TextBox,
};

#[cfg(test)]
mod fuzz;

/// The tallest the window gets, its border included.
const MAX_HEIGHT: u16 = 20;

/// How wide the window is, in percent of the editor.
const WIDTH: u8 = 80;

/// Where the entry for a diagnostic starts in the text, and the bytes of the document it is of.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub(crate) line: usize,
    pub(crate) range: Range<usize>,
}

/// A window over the middle of the editor with the messages of diagnostics in a read-only box,
/// to read and copy. Picking an entry closes it, for the editor to select what it is of. The
/// editor says what is in it and keeps it up to date. It answers to
/// `[keys.diagnostics.<mode>]`.
///
/// After every public call the box is read-only and not in insert mode, and the entries start
/// on later lines one after the other. `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct DiagnosticsOverlay {
    text: TextBox,
    entries: Vec<Entry>,
    /// What was picked and not yet taken.
    wanted: Option<Range<usize>>,
}

impl DiagnosticsOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let mut text = TextBox::new(
            Rect::new(0, 0, Area::new(0, 0)),
            config,
            Target::Overlay(OverlayKind::Diagnostics),
        )?;
        text.text_mut().set_read_only(true);
        text.set_searchable(true);
        text.text_mut().set_growable();
        Ok(Self {
            text,
            entries: Vec::new(),
            wanted: None,
        })
    }

    /// Starts over, empty until `list`.
    pub(crate) fn open(&mut self) {
        self.entries.clear();
        self.wanted = None;
        drop(self.text.open_buffer(Buffer::new()));
        self.text.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
    }

    /// Makes the window say `text`, whose entries are `entries` in order. The cursor stays
    /// where it is.
    pub(crate) fn list(&mut self, text: &str, entries: Vec<Entry>) {
        self.entries = entries;
        // Messages are UTF-8 and short of what a buffer holds, so they are never refused
        self.text
            .text_mut()
            .update(text.as_bytes())
            .expect("the messages of a file fit a buffer");
        self.check_invariants();
    }

    /// Puts the cursor on the first line of the entry number `at`.
    pub(crate) fn go_to_entry(&mut self, at: usize) {
        if let Some(entry) = self.entries.get(at) {
            self.text.text_mut().go_to_line(entry.line + 1);
        }
    }

    /// What was picked, once for each pick.
    pub(crate) fn take_wanted(&mut self) -> Option<Range<usize>> {
        self.wanted.take()
    }

    /// The entry the cursor is in.
    fn picked(&self) -> Option<&Entry> {
        let line = self.text.text().head_line();
        self.entries.iter().rev().find(|entry| entry.line <= line)
    }
}

impl Overlay for DiagnosticsOverlay {
    fn title(&self) -> &'static str {
        "Diagnostics"
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some("Enter jump · Esc close")
    }
    /// Feeds `key` to the box and leaves the editor's requests in `requests`, which this clears
    /// first. A pick is kept for `take_wanted` and asks for the window to be closed.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.text.key_press(key, requests);
        // The text is the servers', so there is nothing to type
        if self.text.text().mode() == Mode::Insert {
            self.text.text_mut().set_mode(Mode::Normal);
        }
        let pick = Action::Overlay(OverlayAction::Diagnostics(DiagnosticsAction::Pick));
        if requests.contains(&pick) {
            requests.retain(|action| *action != pick);
            self.wanted = self.picked().map(|entry| entry.range.clone());
            self.check_invariants();
            return Ok(Handled::Close);
        }
        self.check_invariants();
        Ok(handled)
    }

    fn close(&mut self) -> Option<Output> {
        self.text.close_find();
        None
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        Ok(self.text.set_config(config)?)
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
        self.text.check_invariants();
        assert!(self.text.text().is_read_only(), "the text is the servers'");
        assert!(
            self.text.text().mode() != Mode::Insert,
            "key_press takes the box out of insert mode"
        );
        assert!(
            self.entries
                .is_sorted_by(|left, right| left.line < right.line),
            "the editor writes each entry after the one before"
        );
    }
}

impl Element for DiagnosticsOverlay {
    fn is_dirty(&self) -> bool {
        self.text.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.text.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        canvas.child(&mut self.text, rect);
    }
}
