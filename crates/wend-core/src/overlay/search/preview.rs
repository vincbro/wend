use std::path::Path;

use wend_ui::Handled;

use crate::{
    buffer::Buffer,
    config::{Config, Target},
    frame::{Area, Rect},
    input::{
        Mode,
        action::{Action, OverlayKind},
        key::Key,
    },
    layout::{Canvas, Element},
    overlay::Result,
    text_box::TextBox,
};

/// The file a result names, as it is named, and the line in it for a result that has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Named {
    pub(super) path: Box<Path>,
    pub(super) line: Option<usize>,
}

/// Shows the file the result under the cursor names, read-only.
///
/// It reads nothing itself. When the file it follows changes it has a request to take, and shows
/// what it is given for the newest one. Until that comes it goes on showing the file before, so
/// moving down the results doesn't flash.
///
/// Its text box is frozen until it is given the keys, so it shows no cursor, and keeps its scroll
/// when it loses them. Only another file starts from the top again.
///
/// After every public call its text box is read-only, and only a file that is followed has a
/// request waiting, which `check_invariants` checks.
#[derive(Debug)]
pub(super) struct Preview {
    text_box: TextBox,
    /// What it is to show, none when no result names a file.
    followed: Option<Named>,
    /// The number of the newest request, which the answer to it carries.
    latest: u64,
    /// Whether the file followed is still to be asked for.
    has_request: bool,
    /// The file the text box holds, which is the one before while the one followed is read, and
    /// none until a file has been.
    shown: Option<Box<Path>>,
    /// The line to scroll to at the next draw, when the text box knows its size.
    scroll_to: Option<usize>,
}

impl Preview {
    pub(super) fn new(config: &Config) -> Result<Self> {
        let rect = Rect::new(0, 0, Area::new(0, 0));
        let mut text_box = TextBox::new(rect, config, Target::Overlay(OverlayKind::Search))?;
        text_box.set_read_only(true);
        text_box.set_searchable(true);
        text_box.set_frozen(true);
        Ok(Self {
            text_box,
            followed: None,
            latest: 0,
            has_request: false,
            shown: None,
            scroll_to: None,
        })
    }

    /// Shows what `named` names from now on. The same file at another line only scrolls, and no
    /// file at all asks for nothing and keeps the text, which is still drawn as it leaves.
    pub(super) fn follow(&mut self, named: Option<Named>) {
        if named == self.followed {
            return;
        }
        let path = |named: &Option<Named>| named.as_ref().map(|named| named.path.clone());
        if path(&named) == path(&self.followed) {
            self.scroll_to = named.as_ref().and_then(|named| named.line);
        } else {
            self.latest += 1;
            self.has_request = named.is_some();
        }
        self.followed = named;
        self.check_invariants();
    }

    /// Asks for the file again though it is the same, since it may have changed since it was.
    pub(super) fn refresh(&mut self) {
        self.latest += 1;
        self.has_request = self.followed.is_some();
        self.check_invariants();
    }

    /// The file to ask the frontend for and the number to ask with, once.
    pub(super) fn take_request(&mut self) -> Option<(u64, Box<Path>)> {
        if !self.has_request {
            return None;
        }
        self.has_request = false;
        let named = self.followed.as_ref()?;
        Some((self.latest, named.path.clone()))
    }

    /// Shows `buffer`, which answers request `id`, unless a newer one has been made since.
    /// Returns whether it does.
    pub(super) fn show(&mut self, id: u64, buffer: Buffer) -> bool {
        let Some(named) = self.followed.as_ref().filter(|_| id == self.latest) else {
            return false;
        };
        self.scroll_to = named.line;
        self.shown = Some(named.path.clone());
        // A search typed in the file before is no search of this one
        self.text_box.close_find();
        drop(self.text_box.open_buffer(buffer));
        self.check_invariants();
        true
    }

    /// Whether there is something to see: a result names a file, and a file has been read.
    pub(super) fn is_shown(&self) -> bool {
        self.followed.is_some() && self.shown.is_some()
    }

    /// Gives it the keys, or takes them away.
    pub(super) fn set_focused(&mut self, is_focused: bool) {
        if !is_focused {
            self.text_box.close_find();
        }
        self.text_box.set_frozen(!is_focused);
        self.text_box.set_mode(Mode::Normal);
        self.check_invariants();
    }

    /// Feeds `key` to the text box, see `TextBox::key_press`.
    pub(super) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Handled {
        let handled = self.text_box.key_press(key, requests);
        self.check_invariants();
        handled
    }

    pub(super) fn mode(&self) -> Mode {
        self.text_box.mode()
    }

    /// The file it shows and the line of it the cursor is on, counted from 1. None until a file
    /// has been read.
    pub(super) fn cursor(&self) -> Option<Named> {
        Some(Named {
            path: self.shown.clone()?,
            line: Some(self.text_box.head_line() + 1),
        })
    }

    /// The text box and the file it is of, for the editor to highlight. None while nothing is
    /// shown.
    pub(super) fn text_mut(&mut self) -> Option<(&mut TextBox, &Path)> {
        let path = self.shown.as_deref()?;
        Some((&mut self.text_box, path))
    }

    /// Whether what it draws changed. A line to scroll to doesn't count: it waits for a draw
    /// that may never come, on a screen with no room for a preview, and whatever sets it changes
    /// the text or the cursor of the results too.
    pub(super) fn is_dirty(&self) -> bool {
        self.text_box.is_dirty()
    }

    /// Says it is up to date on screen, for a draw that leaves it out.
    pub(super) fn mark_drawn(&mut self) {
        self.text_box.mark_drawn();
    }

    /// Draws the text in `rect`, scrolled to the line of the result and with that line marked.
    pub(super) fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        // Without room there is nowhere to scroll, so the line waits for a draw with some
        if !rect.area.is_empty()
            && let Some(line) = self.scroll_to.take()
        {
            self.text_box.resize(rect);
            self.text_box.go_to_line(line);
        }
        let line = self.followed.as_ref().and_then(|named| named.line);
        // A result can say line 0, which is the first one too
        self.text_box
            .set_marked_line(line.map(|line| line.saturating_sub(1)));
        canvas.child(&mut self.text_box, rect);
    }

    pub(super) fn set_config(&mut self, config: &Config) -> Result<()> {
        let result = self.text_box.set_config(config);
        self.check_invariants();
        Ok(result?)
    }

    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.text_box.check_invariants();
        assert!(
            self.text_box.is_read_only(),
            "a preview is made read-only and nothing changes that"
        );
        assert!(
            !self.has_request || self.followed.is_some(),
            "follow and refresh only make a request for a file that is followed"
        );
    }
}
