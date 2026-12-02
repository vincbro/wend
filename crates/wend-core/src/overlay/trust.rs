use std::path::Path;

use crate::{
    buffer::Buffer,
    config::{Config, Target},
    frame::{Area, Rect},
    input::{
        Mode,
        action::{Action, EditorAction, OverlayAction, OverlayKind, TrustAction},
        key::Key,
    },
    layout::{Canvas, Element, Fit, Layout, Size, divider},
    output::Output,
    text_box::{Result, TextBox},
};

#[cfg(test)]
mod fuzz;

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
    pub(crate) fn new(config: &Config, folder: &Path) -> Result<Self> {
        let mut choices = TextBox::new(
            Rect::new(0, 0, Area::new(0, 0)),
            config,
            Target::Overlay(OverlayKind::Trust),
        )?;
        choices.set_read_only(true);

        let mut prompt = TextBox::new(
            Rect::new(0, 0, Area::new(0, 0)),
            config,
            Target::Overlay(OverlayKind::Trust),
        )?;
        prompt.set_read_only(true);
        let mut overlay = Self {
            prompt,
            choices,
            folder: folder.into(),
            answer: None,
        };
        overlay.reopen(folder);
        Ok(overlay)
    }

    /// Asks about `folder`, with the cursor on "NO".
    pub(crate) fn reopen(&mut self, folder: &Path) {
        self.folder = folder.into();
        self.answer = None;
        let prompt = format!("Do you trust {}?", self.folder.to_string_lossy());
        drop(self.prompt.open_buffer(Buffer::from(prompt.as_str())));

        drop(self.choices.open_buffer(Buffer::from(CHOICES)));
        self.choices.set_mode(Mode::Normal);
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        self.prompt.set_config(config)?;
        self.choices.set_config(config)
    }

    /// Feeds `key` to the list and leaves the editor's requests in `requests`, which this clears
    /// first. A pick is kept for `take_answer` and asks for the overlay to be closed.
    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) {
        self.choices.key_press(key, requests);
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
            requests.push(Action::Editor(EditorAction::CloseOverlay));
        }
    }

    /// The answer to give the frontend, if one was picked.
    pub(crate) fn take_answer(&mut self) -> Option<Output> {
        self.answer.take()
    }

    /// Checks the rules of both boxes. Debug builds only.
    pub(crate) fn check_invariants(&self) {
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
    fn layout(&self) -> Layout {
        Layout::Float(Fit::centered(Size::Percent(80), Size::Fixed(6)))
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let (top, bottom) = rect.split_top(2);
        let (divider, top) = top.split_bottom(1);
        divider::draw(divider, canvas);
        canvas.child(&mut self.prompt, top);
        canvas.child(&mut self.choices, bottom);
    }
}
