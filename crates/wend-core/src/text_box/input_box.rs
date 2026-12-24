use std::num::NonZeroUsize;

use wend_term::{
    canvas::{Canvas, Element, Sketch},
    frame::{Area, CellPosition, Grapheme, Rect},
    number,
};
use wend_text::{
    Mode, TextAction,
    buffer::Buffer,
    text::{Direction, Motion},
};
use wend_ui::Handled;

use crate::{
    config::{Config, Target},
    input::{
        action::{Action, TextBoxAction},
        key::Key,
    },
    text_box::{Result, TextBox},
};

#[cfg(test)]
mod fuzz;

/// A one-line text box after a prompt, which is what the command line and the search type in. It
/// starts in insert mode and answers to the keys of `target`.
///
/// After every public call the text is one line, and the box has the keys exactly while it is in
/// insert mode, which is also how it starts. `check_invariants` checks the text box it holds.
///
/// Its one line wraps, and it says how many rows that takes, for an owner that grows with it.
///
/// It draws no border and fills what it is given. Who owns the box puts it in a pane, or in an
/// overlay, which has one, and decides where it goes and what its keys run.
#[derive(Debug, Clone)]
pub(crate) struct InputBox {
    prompt: &'static str,
    text_box: TextBox,
}

impl InputBox {
    /// The most rows an input box grows to.
    pub(crate) const MAX_ROWS: u16 = 5;

    /// Fails when the keys of `config` for `target` can't make key trees.
    pub(crate) fn new(config: &Config, target: Target, prompt: &'static str) -> Result<Self> {
        let mut text_box = TextBox::new(Rect::new(0, 0, Area::new(0, 0)), config, target)?;
        text_box.text_mut().limit_lines(NonZeroUsize::MIN);
        text_box.text_mut().set_growable();
        text_box.text_mut().set_mode(Mode::Insert);
        Ok(Self { prompt, text_box })
    }

    pub(crate) fn text_box(&self) -> &TextBox {
        &self.text_box
    }

    /// The mode of the box, which says whether it has the keys: it does while it is in insert
    /// mode.
    pub(crate) fn mode(&self) -> Mode {
        self.text_box().text().mode()
    }

    pub(crate) fn set_mode(&mut self, mode: Mode) {
        self.text_box.text_mut().set_mode(mode);
        self.check_invariants();
    }

    pub(crate) fn has_focus(&self) -> bool {
        self.mode() == Mode::Insert
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        let result = self.text_box.set_config(config);
        self.check_invariants();
        result
    }

    /// Throws away what is typed, and gives the box the keys again as it has when it is new.
    pub(crate) fn clear(&mut self) {
        drop(self.text_box.open_buffer(Buffer::new()));
        self.text_box.text_mut().set_mode(Mode::Insert);
        self.check_invariants();
    }

    /// Replaces the text with `text`, moves the cursor to the end, and keeps insert mode.
    pub(crate) fn set_text(&mut self, text: &str) {
        drop(self.text_box.open_buffer(Buffer::from(text)));
        self.text_box
            .perform(TextBoxAction::Text(TextAction::Motion(Motion::Line(
                Direction::Forward,
            ))));
        self.text_box
            .perform(TextBoxAction::Text(TextAction::CollapseEnd));
        self.text_box.text_mut().set_mode(Mode::Insert);
        self.check_invariants();
    }

    /// A copy of what is typed.
    pub(crate) fn to_text(&self) -> String {
        self.text_box().text().buffer().rope().to_string()
    }

    /// Replaces the contents of `out` with what is typed when it differs, reusing its memory, and
    /// returns whether it changed.
    pub(crate) fn write_text(&self, out: &mut String) -> bool {
        let rope = self.text_box().text().buffer().rope();
        if *rope == out.as_str() {
            return false;
        }
        out.clear();
        for chunk in rope.chunks() {
            out.push_str(chunk);
        }
        true
    }

    /// Feeds `key` to the text box, see `TextBox::key_press`.
    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Handled {
        let handled = self.text_box.key_press(key, requests);
        self.check_invariants();
        handled
    }

    /// Checks the rules of the text box. Debug builds only.
    pub(crate) fn check_invariants(&self) {
        self.text_box().check_invariants();
    }
}

impl Element for InputBox {
    fn is_dirty(&self) -> bool {
        self.text_box.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let cols = cols.saturating_sub(number::exact(self.prompt.chars().count()));
        self.text_box
            .rows(cols, max.min(Self::MAX_ROWS))
            .max(1)
            .min(max)
    }

    /// Writes the prompt, then the text box takes the rest of the row.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let (prompt, text) = rect.split_left(number::exact(self.prompt.chars().count()));
        for (character, col) in self
            .prompt
            .chars()
            .zip(prompt.col..prompt.col + prompt.area.cols)
        {
            let cell = Sketch {
                grapheme: Grapheme::from_char(character),
                ..Sketch::default()
            };
            canvas.write(CellPosition::new(col, prompt.row), cell);
        }
        canvas.child(&mut self.text_box, text);
    }
}
