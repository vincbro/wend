use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
};
use wend_text::{Mode, buffer::Buffer};
use wend_ui::Handled;
use wend_widgets::window::{Shape, Share};

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, OverlayAction, OverlayKind, ServersAction},
        key::Key,
    },
    output::Output,
    server::ServerKey,
    text_box::TextBox,
};

#[cfg(test)]
mod fuzz;

/// A window over the middle of the editor that lists the language servers, one to a line. The
/// editor says what is in it, keeps it up to date, and opens the log of the one picked over it.
/// It answers to `[keys.servers.<mode>]`.
///
/// After every public call the list is read-only and not in insert mode, since nothing is typed
/// in it. `check_invariants` checks it.
#[derive(Debug)]
pub(crate) struct ServersOverlay {
    list: TextBox,
    /// The server of each line of `list`.
    keys: Vec<ServerKey>,
    /// The server whose log was picked and not yet opened.
    wanted: Option<ServerKey>,
}

impl ServersOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let mut list = TextBox::new(
            Rect::new(0, 0, Area::new(0, 0)),
            config,
            Target::Overlay(OverlayKind::Servers),
        )?;
        list.text_mut().set_read_only(true);
        list.set_searchable(true);
        Ok(Self {
            list,
            keys: Vec::new(),
            wanted: None,
        })
    }

    /// Empties the list, with the cursor on its first line.
    pub(crate) fn open(&mut self) {
        self.wanted = None;
        self.keys.clear();
        drop(self.list.open_buffer(Buffer::new()));
        self.list.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
    }

    /// Makes the list say `text`, whose lines are of the servers `keys` in order. The cursor
    /// stays where it is.
    pub(crate) fn list(&mut self, text: &str, keys: impl Iterator<Item = ServerKey>) {
        self.keys.clear();
        self.keys.extend(keys);
        // A list is short and is UTF-8, so it is never refused
        self.list
            .text_mut()
            .update(text.as_bytes())
            .expect("a list of servers is text that fits a buffer");
        self.check_invariants();
    }

    /// The server whose log was picked, once for each pick.
    pub(crate) fn take_wanted(&mut self) -> Option<ServerKey> {
        self.wanted.take()
    }
}

impl Overlay for ServersOverlay {
    fn title(&self) -> &'static str {
        "Language Servers"
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some("Enter log · Esc close")
    }
    /// Feeds `key` to the list and leaves the editor's requests in `requests`, which this clears
    /// first.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.list.key_press(key, requests);
        // The text is the editor's, so there is nothing to type
        if self.list.text().mode() == Mode::Insert {
            self.list.text_mut().set_mode(Mode::Normal);
        }
        requests.retain(|action| {
            let is_pick = matches!(
                action,
                Action::Overlay(OverlayAction::Servers(ServersAction::Log))
            );
            if is_pick {
                self.wanted = self.keys.get(self.list.text().head_line()).cloned();
            }
            !is_pick
        });
        self.check_invariants();
        Ok(handled)
    }

    fn close(&mut self) -> Option<Output> {
        self.list.close_find();
        None
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        Ok(self.list.set_config(config)?)
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Share(Share { cols: 80, rows: 70 }))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.list.check_invariants();
        assert!(self.list.text().is_read_only(), "the text is the editor's");
        assert!(
            self.list.text().mode() != Mode::Insert,
            "key_press takes the list out of insert mode"
        );
    }
}

impl Element for ServersOverlay {
    fn is_dirty(&self) -> bool {
        self.list.is_dirty()
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        canvas.child(&mut self.list, rect);
    }
}
