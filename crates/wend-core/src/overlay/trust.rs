use std::path::Path;

use wend_term::{
    canvas::{Canvas, Element},
    frame::Rect,
};
use wend_ui::Handled;
use wend_widgets::window::{Fitted, Shape};

use super::{Overlay, Result, widgets::PromptChoices};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, OverlayAction, OverlayKind, TrustAction},
        key::Key,
    },
    output::Output,
};

#[cfg(test)]
mod fuzz;

/// The most rows the question grows to, which holds a long folder.
const PROMPT_ROWS: u16 = 8;

/// The tallest the overlay gets: the question, a line, the choices, which may wrap in a narrow
/// terminal, and the border.
const MAX_HEIGHT: u16 = PROMPT_ROWS + 1 + 4 + 2;

/// How wide the window is, in percent of the editor.
const WIDTH: u8 = 80;

/// The list, one choice to a line. The lines are short and leave the folder out, since a line
/// that wrapped would take more than one step down to leave.
const CHOICES: &str = "NO, don't trust this folder\nYES, trust it and run its code";

/// A question that names a folder, over a read-only list that answers whether it is trusted.
/// Enter picks the line the cursor is on,
/// which answers with `Output::Trust` and closes it. Closing it any other way answers nothing.
///
/// "NO" is the first line, where the cursor starts, so an Enter meant for something else never
/// trusts a folder. The list has the keys and answers to `[keys.trust.<mode>]`.
///
/// After every public call `body` keeps its read-only invariants. `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct TrustOverlay {
    body: PromptChoices,
    /// The folder asked about.
    folder: Box<Path>,
    /// The answer to give the frontend, until the editor takes it.
    answer: Option<Output>,
}

impl TrustOverlay {
    /// Builds a question that is closed. `open` says which folder it is about.
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let body = PromptChoices::new(config, Target::Overlay(OverlayKind::Trust), PROMPT_ROWS)?;
        Ok(Self {
            body,
            folder: Path::new("").into(),
            answer: None,
        })
    }

    /// Asks about `folder`, with the cursor on "NO".
    pub(crate) fn open(&mut self, folder: &Path) {
        self.folder = folder.into();
        self.answer = None;
        let prompt = format!("Do you trust {}?", self.folder.to_string_lossy());
        self.body.set_header_text(&prompt);
        self.body.set_choices_text(CHOICES);
        self.check_invariants();
    }
}

impl Overlay for TrustOverlay {
    fn title(&self) -> &'static str {
        "Trust"
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some("Enter pick · Esc close")
    }

    /// Feeds `key` to the list and leaves the editor's requests in `requests`, which this clears
    /// first. A pick is kept for `take_output` and asks for the overlay to be closed.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.body.key_press(key, requests);
        let pick = Action::Overlay(OverlayAction::Trust(TrustAction::Pick));
        if requests.contains(&pick) {
            requests.retain(|action| *action != pick);
            self.answer = Some(Output::Trust {
                folder: self.folder.clone(),
                trusted: self.body.head_line() == 1,
            });
            self.check_invariants();
            return Ok(Handled::Close);
        }
        self.check_invariants();
        Ok(handled)
    }

    fn close(&mut self) -> Option<Output> {
        None
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.body.set_config(config)
    }

    /// The answer to give the frontend, if one was picked.
    fn take_output(&mut self) -> Option<Output> {
        self.answer.take()
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Content(Fitted {
            cols: WIDTH,
            rows: MAX_HEIGHT,
        }))
    }

    /// Checks the rules of both boxes. Debug builds only.
    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.body.check_invariants();
    }
}

impl Element for TrustOverlay {
    fn is_dirty(&self) -> bool {
        self.body.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.body.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.body.render(rect, canvas);
    }
}
