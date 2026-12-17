use std::mem;

use wend_ui::{Align, Float, Id, Insets, Size, Spec};

use super::{
    ColumnPolicy, Direction, Result, Selection, TextBox, input_box::InputBox, units,
    wrap::ScrollOffset,
};
use crate::{
    config::{Config, Target},
    frame::Rect,
    input::{
        action::{Action, FindAction, OverlayAction, OverlayKind},
        key::Key,
    },
    layout::{Canvas, Element, Layout, Pane},
};

const PROMPT_BOX: Id = Id::new(0);

/// What stands before the query.
const PROMPT: &str = "/ ";

/// The prompt a text box searches its own text with, along the bottom of its rect while it is
/// open, floating over the text. A match is scrolled to the middle of the box, clear of it.
///
/// The selection and the scroll the box had when the prompt opened are kept: closing without
/// confirming goes back to them. The prompt is one line of text, which `check_invariants` checks
/// through its input box.
#[derive(Debug, Clone)]
pub(super) struct FindPrompt {
    input: Pane<InputBox>,
    origin: Selection,
    /// Where the text was scrolled to, to go back to with the selection.
    scroll: ScrollOffset,
    /// What the text was last searched for, to see when it changed.
    searched: String,
    confirmed: bool,
    /// The rows of the prompt, which grows with its query: its line and the border around it.
    height: u16,
}

impl FindPrompt {
    /// The most rows the prompt grows to.
    const MAX_HEIGHT: u16 = InputBox::MAX_ROWS + 2 * Pane::<InputBox>::BORDER;

    pub(super) fn set_config(&mut self, config: &Config) -> Result<()> {
        self.input.inner_mut().set_config(config)
    }
}

impl TextBox {
    /// Opens the prompt of a box that can be searched, and does nothing for one that can't.
    pub(super) fn open_find(&mut self) {
        if !self.searching.is_searchable() || self.find.is_some() {
            return;
        }
        self.is_dirty = true;
        // The config was checked when it was set, and that built the keys of this target too
        let Ok(input) = InputBox::new(&self.config, Target::Overlay(OverlayKind::Find), PROMPT)
        else {
            return;
        };
        self.find = Some(Box::new(FindPrompt {
            input: Pane::new(Layout::FILL, input),
            origin: self.selection,
            scroll: self.viewport.wrap().scroll_offset(),
            searched: String::new(),
            confirmed: false,
            height: 0,
        }));
        self.fit_find();
    }

    /// Feeds `key` to the prompt, and searches again when the query changed. The actions the
    /// prompt doesn't own are added to `requests`, which this clears first.
    pub(super) fn find_key_press(&mut self, key: Key, requests: &mut Vec<Action>) {
        let Some(find) = self.find.as_deref_mut() else {
            return;
        };
        find.input.inner_mut().key_press(key, requests);
        let mut close = false;
        requests.retain(|action| match action {
            Action::Overlay(OverlayAction::Find(FindAction::Confirm)) => {
                find.confirmed = true;
                close = true;
                false
            }
            Action::Overlay(OverlayAction::Find(FindAction::Close)) => {
                close = true;
                false
            }
            Action::TextBox(_)
            | Action::Editor(_)
            | Action::Scratch(_)
            | Action::Overlay(
                OverlayAction::Test(_)
                | OverlayAction::Command(_)
                | OverlayAction::Search(_)
                | OverlayAction::Diagnostics(_)
                | OverlayAction::Servers(_)
                | OverlayAction::Trust(_),
            ) => true,
        });
        let changed = find.input.inner().write_text(&mut find.searched);
        let origin = find.origin;
        // Before the search, which keeps its match clear of the prompt
        self.fit_find();
        if close {
            self.close_find();
        } else if changed {
            let searched = self
                .find
                .as_deref_mut()
                .map(|find| mem::take(&mut find.searched))
                .unwrap_or_default();
            self.find_from(&searched, origin);
            if let Some(find) = self.find.as_deref_mut() {
                find.searched = searched;
            }
        }
    }

    /// Closes the prompt. A confirmed one keeps the match selected and the query for `n` and
    /// `p`, and any other puts the selection back.
    pub(crate) fn close_find(&mut self) {
        let Some(find) = self.find.take() else {
            return;
        };
        self.is_dirty = true;
        if find.confirmed {
            self.set_query(&find.searched);
        } else {
            // The view is put back too, which the search scrolled to show its matches
            self.rebuild_at(find.scroll);
            self.set_selection(find.origin, ColumnPolicy::Sync);
        }
        self.check_invariants();
    }

    /// The rect the prompt takes along the bottom, over the text, none while it is closed.
    pub(super) fn prompt_rect(&self) -> Option<Rect> {
        let height = units::from_cells(self.find.as_ref()?.height);
        let within = units::from_rect(self.rect);
        let spec = Spec::row().size(Size::GROW, Size::Fixed(height));
        let bottom = Float::inside(Align::Start, Align::End, Insets::NONE);
        Some(units::to_rect(bottom.place(
            PROMPT_BOX,
            within,
            within,
            &spec,
            &mut (),
        )))
    }

    #[must_use]
    pub fn is_finding(&self) -> bool {
        self.find.is_some()
    }

    /// Whether the text on `row` is under the prompt, where it can't be read.
    fn under_prompt(&self, row: usize) -> bool {
        self.prompt_rect()
            .is_some_and(|prompt| row >= usize::from(prompt.row - self.rect.row))
    }

    /// Selects `selection`, a match, and scrolls to put it in the middle of the box when it was
    /// off screen or under the prompt. One that is already in view stays where it is, so the
    /// text doesn't jump for a match that is already readable.
    pub(super) fn show_match(&mut self, selection: Selection) {
        self.refresh_wrap();
        let covered = self
            .viewport
            .wrap()
            .find_byte(selection.head())
            .is_none_or(|pos| self.under_prompt(pos.row));
        self.set_selection(selection, ColumnPolicy::Sync);
        if covered {
            self.center_head();
        }
        self.check_invariants();
    }

    /// Scrolls so the head is on the middle row, as far as the text allows: a head near the start
    /// or the end of the text stays where it is.
    fn center_head(&mut self) {
        let Some(pos) = self.head_position() else {
            return;
        };
        let middle = self.rect.area.height() / 2;
        if pos.row > middle {
            self.scroll(Direction::Forward, pos.row - middle);
        } else {
            self.scroll(Direction::Backward, middle - pos.row);
        }
    }

    /// Gives the prompt the rows its query takes in the box as it is now.
    fn fit_find(&mut self) {
        let area = self.rect.area;
        if let Some(find) = self.find.as_deref_mut() {
            find.height = find.input.rows(area.cols, FindPrompt::MAX_HEIGHT);
        }
    }

    /// Draws the prompt into its rect.
    pub(super) fn render_find(&mut self, canvas: &mut Canvas<'_>) {
        // The box may have been resized since the last key
        self.fit_find();
        let Some(rect) = self.prompt_rect() else {
            return;
        };
        if let Some(find) = self.find.as_deref_mut() {
            canvas.child(&mut find.input, rect);
        }
    }
}

impl FindPrompt {
    /// Checks the rules of the prompt's text box. Debug builds only.
    pub(super) fn check_invariants(&self) {
        self.input.inner().check_invariants();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        input::{action::TextBoxAction, key::KeyCode},
        text_box::tests,
    };

    #[test]
    fn the_prompt_grows_as_its_query_wraps() {
        let mut text_box = tests::text_box("abc", 10, 20);
        text_box.set_searchable(true);
        text_box.perform(TextBoxAction::Find);
        let short = text_box.prompt_rect().unwrap();

        let mut requests = vec![];
        for c in "abcdefghijklmnop".chars() {
            text_box.key_press(Key::new(KeyCode::Char(c)), &mut requests);
        }
        let long = text_box.prompt_rect().unwrap();

        assert_eq!(short.area.rows, 3, "a line and the border");
        assert!(long.area.rows > 3, "got {long:?}");
        assert_eq!(long.row + long.area.rows, 20, "it grows upward");
    }
}
