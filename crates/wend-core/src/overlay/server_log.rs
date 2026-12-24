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

/// How many lines the log may grow past what is kept before the editor fills it again.
const SPARE_LINES: usize = 1000;

/// The log of one language server, in a window that opens over the list of the servers. The
/// editor says what is in it, and keeps it up to date. It answers to `[keys.servers.<mode>]`, as
/// the list does.
///
/// After every public call the log is read-only and not in insert mode, since nothing is typed
/// in it. `check_invariants` checks it.
#[derive(Debug)]
pub(crate) struct ServerLogOverlay {
    log: TextBox,
    /// The server whose log this is, none until the first one is shown.
    of: Option<ServerKey>,
    /// The lines appended to the log since it was filled.
    appended: usize,
    /// Whether the log was filled since it was drawn.
    is_filled: bool,
}

impl ServerLogOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let mut log = TextBox::new(
            Rect::new(0, 0, Area::new(0, 0)),
            config,
            Target::Overlay(OverlayKind::Servers),
        )?;
        log.text_mut().set_read_only(true);
        log.set_searchable(true);
        Ok(Self {
            log,
            of: None,
            appended: 0,
            is_filled: false,
        })
    }

    /// Makes `text` the log of `key`, with the cursor at its end.
    pub(crate) fn fill(&mut self, key: ServerKey, text: &str) {
        self.of = Some(key);
        self.appended = 0;
        self.is_filled = true;
        drop(self.log.open_buffer(Buffer::from(text)));
        let shown = self.log.text_mut();
        shown.set_mode(Mode::Normal);
        shown.go_to_line(usize::MAX);
        self.check_invariants();
    }

    /// Whether this is the log of `key`.
    pub(crate) fn is_of(&self, key: &ServerKey) -> bool {
        self.of.as_ref() == Some(key)
    }

    /// Adds pre-truncated `text` (`lines` lines) to the log, if it is the one of `key`. Returns
    /// whether it has grown so far past what is kept that it should be filled again.
    pub(crate) fn append(&mut self, key: &ServerKey, text: &str, lines: usize) -> bool {
        if !self.is_of(key) || text.is_empty() || lines == 0 {
            return false;
        }
        // Once for the whole of it, since each append lays the box out again
        self.log.text_mut().append(text);
        self.appended += lines;
        self.check_invariants();
        self.appended > SPARE_LINES
    }
}

impl Overlay for ServerLogOverlay {
    fn title(&self) -> &'static str {
        "Server Log"
    }
    /// Feeds `key` to the log and leaves the editor's requests in `requests`, which this clears
    /// first.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.log.key_press(key, requests);
        // The text is the editor's, so there is nothing to type
        if self.log.text().mode() == Mode::Insert {
            self.log.text_mut().set_mode(Mode::Normal);
        }
        // The keys are the list's too, and there is no log to open from a log
        requests.retain(|action| {
            !matches!(
                action,
                Action::Overlay(OverlayAction::Servers(ServersAction::Log))
            )
        });
        self.check_invariants();
        Ok(handled)
    }

    fn close(&mut self) -> Option<Output> {
        self.log.close_find();
        None
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        Ok(self.log.set_config(config)?)
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Share(Share { cols: 80, rows: 70 }))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.log.check_invariants();
        assert!(self.log.text().is_read_only(), "the text is the editor's");
        assert!(
            self.log.text().mode() != Mode::Insert,
            "key_press takes the log out of insert mode"
        );
    }
}

impl Element for ServerLogOverlay {
    fn is_dirty(&self) -> bool {
        self.is_filled || self.log.is_dirty()
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.is_filled = false;
        canvas.child(&mut self.log, rect);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn append_ignores_empty_chunks() {
        let mut overlay = ServerLogOverlay::new(&Config::default()).unwrap();
        let key = ServerKey {
            name: "ra".into(),
            root: Path::new("/p").into(),
        };
        overlay.fill(key.clone(), "start\n");
        let before = overlay.log.text().buffer().rope().to_string();

        assert!(!overlay.append(&key, "", 0));
        assert_eq!(
            overlay.log.text().buffer().rope().to_string(),
            before,
            "an empty chunk must not append a blank line"
        );
    }
}
