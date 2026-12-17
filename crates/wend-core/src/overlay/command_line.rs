use wend_ui::Handled;

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    frame::Rect,
    input::{
        Mode,
        action::{Action, CommandAction, OverlayAction, OverlayKind, Scope},
        key::Key,
    },
    layout::{Canvas, Element, Fit, Layout, Pane, Size},
    output::Output,
    text_box::input_box::InputBox,
};

#[cfg(test)]
mod fuzz;

/// What stands before the text of the command.
const PROMPT: &str = ": ";

/// How many rows the command line takes, the one of its text and the border the overlay gets.
const MAX_HEIGHT: u16 = InputBox::MAX_ROWS + 2 * Pane::<InputBox>::BORDER;

/// How wide the box the command is typed in is, or all of the editor when it is narrower, so
/// that a small terminal still has room for the text.
const WIDTH: Size = Size::Percent(50);

/// An input box with the keys of `[keys.command.<mode>]`, over the middle of the editor. Running
/// it closes it and runs the action its text names in the scratch's scope.
#[derive(Debug)]
pub(crate) struct CommandLine {
    input: InputBox,
}

impl CommandLine {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        Ok(Self {
            input: InputBox::new(config, Target::Overlay(OverlayKind::Command), PROMPT)?,
        })
    }

    /// Gives the box the keys again, with the text it was closed with. The text only goes when
    /// the command is run.
    pub(crate) fn open(&mut self) {
        self.input.set_mode(Mode::Insert);
        self.check_invariants();
    }
}

impl Overlay for CommandLine {
    /// Feeds `key` to the text box and, when it ran the command, replaces what it asked for with
    /// the action the text names, clears the text and is done. The others are added to
    /// `requests`, which this clears first.
    ///
    /// Fails when the text names no action.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.input.key_press(key, requests);
        let runs = requests.iter().any(|action| {
            matches!(
                action,
                Action::Overlay(OverlayAction::Command(CommandAction::Run))
            )
        });
        if !runs {
            return Ok(handled);
        }
        requests.clear();
        let text = self.input.to_text();
        self.input.clear();
        let text = text.trim();
        if text.is_empty() {
            self.check_invariants();
            return Ok(Handled::Close);
        }
        let result = Action::parse(Scope::Scratch, text).map(|action| requests.push(action));
        self.check_invariants();
        result?;
        Ok(Handled::Close)
    }

    fn close(&mut self) -> Option<Output> {
        None
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    fn set_config(&mut self, config: &Config) -> Result<()> {
        Ok(self.input.set_config(config)?)
    }

    /// Checks the rules of the text box. Debug builds only.
    fn check_invariants(&self) {
        self.input.check_invariants();
    }
}

impl Element for CommandLine {
    fn is_dirty(&self) -> bool {
        self.input.is_dirty()
    }

    /// The input box at the middle of the editor.
    fn layout(&self) -> Layout {
        Layout::Float(Fit::centered(WIDTH, Size::Content { max: MAX_HEIGHT }))
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.input.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        canvas.child(&mut self.input, rect);
    }
}
