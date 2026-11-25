use crate::{
    config::{Config, Target},
    frame::Rect,
    input::{
        self, Mode,
        action::{Action, CommandAction, EditorAction, OverlayAction, OverlayKind, Scope},
        key::Key,
    },
    layout::{Canvas, Element, Fit, Layout, Pane, Size},
    text_box::{Result, input_box::InputBox},
};

/// What stands before the text of the command.
const PROMPT: &str = ": ";

/// How many rows the command line takes, the one of its text and the border the overlay gets.
const HEIGHT: u16 = InputBox::HEIGHT + 2 * Pane::<InputBox>::BORDER;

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
    pub(crate) fn reopen(&mut self) {
        self.input.set_mode(Mode::Insert);
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        self.input.set_config(config)
    }

    /// Feeds `key` to the text box and, when it ran the command, replaces what it asked for with
    /// closing the command line and the action the text names, and clears the text. The others
    /// are added to `requests`, which this clears first.
    ///
    /// Fails when the text names no action, after asking for the command line to close.
    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> input::Result<()> {
        self.input.key_press(key, requests);
        let runs = requests.iter().any(|action| {
            matches!(
                action,
                Action::Overlay(OverlayAction::Command(CommandAction::Run))
            )
        });
        if !runs {
            return Ok(());
        }
        requests.clear();
        requests.push(Action::Editor(EditorAction::CloseOverlay));
        let text = self.input.to_text();
        self.input.clear();
        let text = text.trim();
        if text.is_empty() {
            return Ok(());
        }
        requests.push(Action::parse(Scope::Scratch, text)?);
        Ok(())
    }

    /// Checks the rules of the text box. Debug builds only.
    pub(crate) fn check_invariants(&self) {
        self.input.check_invariants();
    }
}

impl Element for CommandLine {
    /// The input box at the middle of the editor.
    fn layout(&self) -> Layout {
        Layout::Float(Fit::centered(WIDTH, Size::Fixed(HEIGHT)))
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        canvas.child(&mut self.input, rect);
    }
}
