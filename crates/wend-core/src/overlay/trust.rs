use std::path::Path;

use wend_ui::Handled;

use super::{
    Overlay, Result,
    window::{Fitted, Shape},
};
use crate::{
    buffer::Buffer,
    config::{Config, Target},
    frame::{Area, Rect},
    input::{
        Mode,
        action::{Action, OverlayAction, OverlayKind, TrustAction},
        key::Key,
    },
    layout::{Canvas, Element, divider},
    output::Output,
    text_box::TextBox,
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
/// After every public call both boxes are read-only and the list is not in insert mode.
/// `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct TrustOverlay {
    prompt: TextBox,
    choices: TextBox,
    /// The folder asked about.
    folder: Box<Path>,
    /// The answer to give the frontend, until the editor takes it.
    answer: Option<Output>,
}

impl TrustOverlay {
    /// Builds a question that is closed. `open` says which folder it is about.
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let mut choices = TextBox::new(
            Rect::new(0, 0, Area::new(0, 0)),
            config,
            Target::Overlay(OverlayKind::Trust),
        )?;
        choices.set_read_only(true);
        choices.set_growable();

        let mut prompt = TextBox::new(
            Rect::new(0, 0, Area::new(0, 0)),
            config,
            Target::Overlay(OverlayKind::Trust),
        )?;
        prompt.set_read_only(true);
        prompt.set_growable();
        prompt.set_frozen(true);
        Ok(Self {
            prompt,
            choices,
            folder: Path::new("").into(),
            answer: None,
        })
    }

    /// Asks about `folder`, with the cursor on "NO".
    pub(crate) fn open(&mut self, folder: &Path) {
        self.folder = folder.into();
        self.answer = None;
        let prompt = format!("Do you trust {}?", self.folder.to_string_lossy());
        drop(self.prompt.open_buffer(Buffer::from(prompt.as_str())));

        drop(self.choices.open_buffer(Buffer::from(CHOICES)));
        self.choices.set_mode(Mode::Normal);
        self.check_invariants();
    }
}

impl Overlay for TrustOverlay {
    /// Feeds `key` to the list and leaves the editor's requests in `requests`, which this clears
    /// first. A pick is kept for `take_output` and asks for the overlay to be closed.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.choices.key_press(key, requests);
        // There is nothing to type
        if self.choices.mode() == Mode::Insert {
            self.choices.set_mode(Mode::Normal);
        }
        let pick = Action::Overlay(OverlayAction::Trust(TrustAction::Pick));
        if requests.contains(&pick) {
            requests.retain(|action| *action != pick);
            self.answer = Some(Output::Trust {
                folder: self.folder.clone(),
                trusted: self.choices.head_line() == 1,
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
        self.prompt.set_config(config)?;
        Ok(self.choices.set_config(config)?)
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
        self.prompt.check_invariants();
        assert!(self.prompt.is_read_only(), "the question is never typed in");
        let choices = &self.choices;
        choices.check_invariants();
        assert!(choices.is_read_only(), "the choices are never typed in");
        assert!(
            choices.mode() != Mode::Insert,
            "key_press takes the box out of insert mode"
        );
    }
}

impl Element for TrustOverlay {
    fn is_dirty(&self) -> bool {
        self.prompt.is_dirty() || self.choices.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let prompt = self.prompt.rows(cols, max.min(PROMPT_ROWS));
        let choices = self.choices.rows(cols, max);
        prompt.saturating_add(1 + choices).min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let rows = self.prompt.rows(rect.area.cols, PROMPT_ROWS);
        let (top, below) = rect.split_top(rows);
        let (divider, bottom) = below.split_top(1);
        divider::draw(divider, canvas);
        canvas.child(&mut self.prompt, top);
        canvas.child(&mut self.choices, bottom);
    }
}
