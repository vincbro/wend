use az::SaturatingAs;
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::{Mode, text::Direction};
use wend_ui::Handled;
use wend_widgets::{
    divider,
    window::{Fitted, Shape},
};

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, CommandAction, OverlayAction, OverlayKind, Scope},
        key::{Key, KeyCode},
    },
    output::Output,
    text_box::{StyledText, TextBox, input_box::InputBox},
};

#[cfg(test)]
mod fuzz;

/// What stands before the text of the command.
const PROMPT: &str = ": ";

/// Maximum completion rows shown below the command prompt.
const MAX_COMPLETIONS: u16 = 8;

/// How many rows the command line takes at most, including its completions list and border.
const MAX_HEIGHT: u16 = InputBox::MAX_ROWS + 1 + MAX_COMPLETIONS + 2;

/// How wide the box the command is typed in is, in percent of the editor.
const WIDTH: u8 = 55;

/// An input box with the keys of `[keys.command.<mode>]`, over the middle of the editor, with
/// live command-name autocompletion below it (`Tab` / `Shift-Tab` to cycle). Running it closes
/// it and runs the action its text names in the scratch's scope.
#[derive(Debug)]
pub(crate) struct CommandLine {
    input: InputBox,
    list: TextBox,
    matches: Vec<(&'static str, &'static str)>,
    selected: Option<usize>,
}

impl CommandLine {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut list = TextBox::new(empty, config, Target::TextBox)?;
        list.text_mut().set_read_only(true);
        list.set_frozen(true);
        list.text_mut().set_growable();

        let mut line = Self {
            input: InputBox::new(config, Target::Overlay(OverlayKind::Command), PROMPT)?,
            list,
            matches: Vec::new(),
            selected: None,
        };
        line.refresh_completions();
        Ok(line)
    }

    /// Gives the box the keys again, with the text it was closed with. The text only goes when
    /// the command is run.
    pub(crate) fn open(&mut self) {
        self.input.set_mode(Mode::Insert);
        self.refresh_completions();
        self.check_invariants();
    }

    fn refresh_completions(&mut self) {
        let query = self.input.to_text();
        self.matches = Action::complete_command(&query);
        self.matches.truncate(usize::from(MAX_COMPLETIONS));
        self.selected = None;
        self.render_list_buffer();
    }

    fn cycle_completion(&mut self, direction: Direction) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        let len = self.matches.len();
        let next = match (self.selected, direction) {
            (None, Direction::Forward) => 0,
            (None, Direction::Backward) => len - 1,
            (Some(index), Direction::Forward) => (index + 1) % len,
            (Some(index), Direction::Backward) => (index + len - 1) % len,
        };
        self.selected = Some(next);
        let (name, _) = self.matches[next];
        self.input.set_text(name);
        self.render_list_buffer();
        true
    }

    fn render_list_buffer(&mut self) {
        let mut styled = StyledText::new();
        for (index, &(name, description)) in self.matches.iter().enumerate() {
            if index > 0 {
                styled.newline();
            }
            if self.selected == Some(index) {
                styled.push_styled("> ", Tag::DiffAdded);
                styled.push_styled(&format!("{name:<18} "), Tag::DiffAdded);
            } else {
                styled.push("  ");
                styled.push_styled(&format!("{name:<18} "), Tag::Info);
            }
            styled.push_styled(description, Tag::LineNumber);
        }
        styled.apply(&mut self.list);
    }
}

impl Overlay for CommandLine {
    fn title(&self) -> &'static str {
        "Command"
    }
    /// Feeds `key` to the text box and, when it ran the command, replaces what it asked for with
    /// the action the text names, clears the text and is done. The others are added to
    /// `requests`, which this clears first.
    ///
    /// Fails when the text names no action.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        if key.code == KeyCode::Tab && !key.modifiers.control && !key.modifiers.alt {
            let direction = if key.modifiers.shift {
                Direction::Backward
            } else {
                Direction::Forward
            };
            if self.cycle_completion(direction) {
                self.check_invariants();
                return Ok(Handled::Consumed);
            }
        }

        let before = self.input.to_text();
        let handled = self.input.key_press(key, requests);
        let runs = requests.iter().any(|action| {
            matches!(
                action,
                Action::Overlay(OverlayAction::Command(CommandAction::Run))
            )
        });
        if !runs {
            if self.input.to_text() != before {
                self.refresh_completions();
            }
            self.check_invariants();
            return Ok(handled);
        }
        requests.clear();
        let text = self.input.to_text();
        self.input.clear();
        self.refresh_completions();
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
        self.input.set_config(config)?;
        self.list.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Content(Fitted {
            cols: WIDTH,
            rows: MAX_HEIGHT,
        }))
    }

    /// Checks the rules of the text box. Debug builds only.
    fn check_invariants(&self) {
        self.input.check_invariants();
        self.list.check_invariants();
        if cfg!(debug_assertions) {
            assert!(
                self.list.text().is_read_only(),
                "command completions are read-only"
            );
            assert!(
                self.list.text().mode() != Mode::Insert,
                "command completions never enter insert mode"
            );
            assert!(
                self.selected.is_none_or(|index| index < self.matches.len()),
                "selected completion index stays within matches"
            );
        }
    }
}

impl Element for CommandLine {
    fn is_dirty(&self) -> bool {
        self.input.is_dirty() || self.list.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let input_rows = self.input.rows(cols, max).max(1);
        if self.matches.is_empty() || max <= input_rows + 1 {
            return input_rows.min(max);
        }
        let list_rows = self
            .matches
            .len()
            .saturating_as::<u16>()
            .min(max.saturating_sub(input_rows + 1));
        input_rows.saturating_add(1 + list_rows).min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        if self.matches.is_empty() || rect.area.rows <= 2 {
            canvas.child(&mut self.input, rect);
            // The list is not shown, which leaves what was put in it dirty, and the editor
            // would draw again and again
            self.list.text_mut().mark_drawn();
            return;
        }
        let input_rows = self
            .input
            .rows(rect.area.cols, rect.area.rows.saturating_sub(2))
            .max(1);
        let (top, below) = rect.split_top(input_rows);
        let (div, bottom) = below.split_top(1);
        canvas.child(&mut self.input, top);
        divider::draw(div, canvas);
        canvas.child(&mut self.list, bottom);
    }
}

#[cfg(test)]
mod tests {
    use wend_term::{frame::Frame, theme::Theme};

    use super::*;

    /// A command line opened, with `typed` typed in it.
    fn line_with(typed: &str) -> CommandLine {
        let mut line = CommandLine::new(&Config::default()).unwrap();
        line.open();
        let mut requests = Vec::new();
        for c in typed.chars() {
            drop(line.key_press(Key::new(KeyCode::Char(c)), &mut requests));
        }
        line
    }

    #[test]
    fn drawing_at_any_height_with_or_without_matches_leaves_nothing_dirty() {
        // The empty text matches every command, the other matches none
        for typed in ["", "zzzzzz"] {
            for rows in [0, 1, 2, 3, 4, 12] {
                let mut line = line_with(typed);
                assert!(line.is_dirty(), "new text changes what is shown");

                let area = Area::new(40, rows);
                let mut frame = Frame::new(area, None);
                let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                line.render(Rect::new(0, 0, area), &mut canvas);

                assert!(
                    !line.is_dirty(),
                    "typed {typed:?}, {rows} rows: a drawn command line is not dirty, or the editor redraws forever"
                );
            }
        }
    }

    #[test]
    fn typing_filters_commands_and_tab_cycles_matches() {
        let config = Config::default();
        let mut line = CommandLine::new(&config).expect("default config builds command line");
        line.open();
        let mut requests = Vec::new();
        for c in "pr".chars() {
            drop(line.key_press(Key::new(KeyCode::Char(c)), &mut requests));
        }
        assert!(line.matches.iter().any(|&(name, _)| name == "progress"));

        drop(line.key_press(Key::new(KeyCode::Tab), &mut requests));
        assert_eq!(line.input.to_text(), "progress");
    }
}
