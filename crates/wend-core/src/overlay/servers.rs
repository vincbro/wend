use super::{Overlay, Result};
use crate::{
    buffer::Buffer,
    config::{Config, Target},
    frame::{Area, Rect},
    input::{
        Mode,
        action::{Action, OverlayAction, OverlayKind, ServersAction},
        key::Key,
    },
    layout::{Canvas, Element, Fit, Layout, Size},
    server::ServerKey,
    text_box::TextBox,
};

#[cfg(test)]
mod fuzz;

/// How many lines the shown log may grow past what is kept before the editor fills it again.
const SPARE_LINES: usize = 1000;

/// A window over the middle of the editor that lists the language servers, one to a line, and
/// shows the log of the one picked. The editor says what is in both, and keeps them up to date.
/// It answers to `[keys.servers.<mode>]`.
///
/// After every public call both boxes are read-only and not in insert mode, since nothing is
/// typed in them. `check_invariants` checks it.
#[derive(Debug)]
pub(crate) struct ServersOverlay {
    list: TextBox,
    log: TextBox,
    /// The server of each line of `list`.
    keys: Vec<ServerKey>,
    /// The server whose log is shown, none while the list is.
    shown: Option<ServerKey>,
    /// The server whose log was picked and not yet filled in.
    wanted: Option<ServerKey>,
    /// The lines appended to the log since it was filled.
    appended: usize,
    /// Whether what is shown changed from one box to the other.
    is_switched: bool,
}

impl ServersOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let text_box = || -> Result<TextBox> {
            let mut text_box = TextBox::new(
                Rect::new(0, 0, Area::new(0, 0)),
                config,
                Target::Overlay(OverlayKind::Servers),
            )?;
            text_box.set_read_only(true);
            text_box.set_searchable(true);
            Ok(text_box)
        };
        Ok(Self {
            list: text_box()?,
            log: text_box()?,
            keys: Vec::new(),
            shown: None,
            wanted: None,
            appended: 0,
            is_switched: false,
        })
    }

    /// Shows the list, with the cursor on its first line.
    pub(crate) fn open(&mut self) {
        self.shown = None;
        self.wanted = None;
        self.is_switched = true;
        self.keys.clear();
        drop(self.list.open_buffer(Buffer::new()));
        self.list.set_mode(Mode::Normal);
        self.check_invariants();
    }

    /// Makes the list say `text`, whose lines are of the servers `keys` in order. The cursor
    /// stays where it is.
    pub(crate) fn list(&mut self, text: &str, keys: impl Iterator<Item = ServerKey>) {
        self.keys.clear();
        self.keys.extend(keys);
        // A list is short and is UTF-8, so it is never refused
        self.list
            .update(text.as_bytes())
            .expect("a list of servers is text that fits a buffer");
        self.check_invariants();
    }

    /// The server whose log was picked, once for each pick.
    pub(crate) fn take_wanted(&mut self) -> Option<ServerKey> {
        self.wanted.take()
    }

    /// Shows `text` as the log of `key`, with the cursor at its end.
    pub(crate) fn show_log(&mut self, key: ServerKey, text: &str) {
        self.shown = Some(key);
        self.appended = 0;
        self.is_switched = true;
        drop(self.log.open_buffer(Buffer::from(text)));
        self.log.set_mode(Mode::Normal);
        self.log.go_to_line(usize::MAX);
        self.check_invariants();
    }

    /// Whether the window is currently showing the log of `key`.
    pub(crate) fn is_showing(&self, key: &ServerKey) -> bool {
        self.shown.as_ref() == Some(key)
    }

    /// Adds pre-truncated `text` (`lines` lines) to the log shown, if it is the one of `key`.
    /// Returns whether it has grown so far past what is kept that it should be filled again.
    pub(crate) fn append(&mut self, key: &ServerKey, text: &str, lines: usize) -> bool {
        if self.shown.as_ref() != Some(key) || text.is_empty() || lines == 0 {
            return false;
        }
        // Once for the whole of it, since each append lays the box out again
        self.log.append(text);
        self.appended += lines;
        self.check_invariants();
        self.appended > SPARE_LINES
    }

    fn active(&self) -> &TextBox {
        if self.shown.is_some() {
            &self.log
        } else {
            &self.list
        }
    }

    fn active_mut(&mut self) -> &mut TextBox {
        if self.shown.is_some() {
            &mut self.log
        } else {
            &mut self.list
        }
    }

    /// Picks the server on the line the list's cursor is on.
    fn pick(&mut self) {
        if self.shown.is_none() {
            self.wanted = self.keys.get(self.list.head_line()).cloned();
        }
    }
}

impl Overlay for ServersOverlay {
    /// Feeds `key` to the box shown and leaves the editor's requests in `requests`, which this
    /// clears first.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<()> {
        let text_box = self.active_mut();
        text_box.key_press(key, requests);
        // The text is the editor's, so there is nothing to type
        if text_box.mode() == Mode::Insert {
            text_box.set_mode(Mode::Normal);
        }
        requests.retain(|action| {
            let is_pick = matches!(
                action,
                Action::Overlay(OverlayAction::Servers(ServersAction::Log))
            );
            if is_pick {
                self.pick();
            }
            !is_pick
        });
        self.check_invariants();
        Ok(())
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.list.set_config(config)?;
        Ok(self.log.set_config(config)?)
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for text_box in [&self.list, &self.log] {
            text_box.check_invariants();
            assert!(text_box.is_read_only(), "the text is the editor's");
            assert!(
                text_box.mode() != Mode::Insert,
                "key_press takes a box out of insert mode"
            );
        }
    }
}

impl Element for ServersOverlay {
    fn is_dirty(&self) -> bool {
        self.is_switched || self.active().is_dirty()
    }

    fn layout(&self) -> Layout {
        Layout::Float(Fit::centered(Size::Percent(80), Size::Percent(70)))
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.is_switched = false;
        canvas.child(self.active_mut(), rect);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn append_ignores_empty_chunks() {
        let mut overlay = ServersOverlay::new(&Config::default()).unwrap();
        let key = ServerKey {
            name: "ra".into(),
            root: Path::new("/p").into(),
        };
        overlay.show_log(key.clone(), "start\n");
        let before = overlay.log.buffer().rope().to_string();

        assert!(!overlay.append(&key, "", 0));
        assert_eq!(
            overlay.log.buffer().rope().to_string(),
            before,
            "an empty chunk must not append a blank line"
        );
    }
}
