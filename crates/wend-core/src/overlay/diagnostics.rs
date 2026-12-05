use std::ops::Range;

use super::Overlay;
use crate::{
    buffer::Buffer,
    config::{Config, Target},
    frame::{Area, Rect},
    input::{
        self, Mode,
        action::{Action, DiagnosticsAction, EditorAction, OverlayAction, OverlayKind},
        key::Key,
    },
    layout::{Canvas, Element, Fit, Layout, Size},
    text_box::{Result, TextBox},
};

#[cfg(test)]
mod fuzz;

/// The tallest the window gets.
const MAX_HEIGHT: u16 = 20;

/// What the window lists the diagnostics of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listed {
    /// The line of this number, counted from 0.
    Line(usize),
    File,
}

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
    listed: Listed,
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
        text.set_read_only(true);
        text.set_searchable(true);
        text.set_growable();
        Ok(Self {
            text,
            listed: Listed::File,
            entries: Vec::new(),
            wanted: None,
        })
    }

    /// Starts listing `listed`, empty until `list`.
    pub(crate) fn open(&mut self, listed: Listed) {
        self.listed = listed;
        self.entries.clear();
        self.wanted = None;
        drop(self.text.open_buffer(Buffer::new()));
        self.text.set_mode(Mode::Normal);
    }

    pub(crate) fn listed(&self) -> Listed {
        self.listed
    }

    /// Makes the window say `text`, whose entries are `entries` in order. The cursor stays
    /// where it is.
    pub(crate) fn list(&mut self, text: &str, entries: Vec<Entry>) {
        self.entries = entries;
        // Messages are UTF-8 and short of what a buffer holds, so they are never refused
        self.text
            .update(text.as_bytes())
            .expect("the messages of a file fit a buffer");
        self.check_invariants();
    }

    /// Puts the cursor on the first line of the entry number `at`.
    pub(crate) fn go_to_entry(&mut self, at: usize) {
        if let Some(entry) = self.entries.get(at) {
            self.text.go_to_line(entry.line + 1);
        }
    }

    /// What was picked, once for each pick.
    pub(crate) fn take_wanted(&mut self) -> Option<Range<usize>> {
        self.wanted.take()
    }

    /// The entry the cursor is in.
    fn picked(&self) -> Option<&Entry> {
        let line = self.text.head_line();
        self.entries.iter().rev().find(|entry| entry.line <= line)
    }
}

impl Overlay for DiagnosticsOverlay {
    /// Feeds `key` to the box and leaves the editor's requests in `requests`, which this clears
    /// first. A pick is kept for `take_wanted` and asks for the window to be closed.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> input::Result<()> {
        self.text.key_press(key, requests);
        // The text is the servers', so there is nothing to type
        if self.text.mode() == Mode::Insert {
            self.text.set_mode(Mode::Normal);
        }
        let pick = Action::Overlay(OverlayAction::Diagnostics(DiagnosticsAction::Pick));
        if requests.contains(&pick) {
            requests.retain(|action| *action != pick);
            self.wanted = self.picked().map(|entry| entry.range.clone());
            requests.push(Action::Editor(EditorAction::CloseOverlay));
        }
        Ok(())
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.text.set_config(config)
    }

    fn check_invariants(&self) {
        self.text.check_invariants();
        assert!(self.text.is_read_only(), "the text is the servers'");
        assert!(
            self.text.mode() != Mode::Insert,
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

    fn layout(&self) -> Layout {
        Layout::Float(Fit::centered(
            Size::Percent(80),
            Size::Content { max: MAX_HEIGHT },
        ))
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.text.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        canvas.child(&mut self.text, rect);
    }
}
