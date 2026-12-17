use wend_ui::Handled;

use super::{Result, input_box::InputBox};
use crate::{
    config::{Config, Target},
    frame::Rect,
    input::{Mode, action::Action, key::Key},
    layout::{Canvas, Element, Layout},
};

#[cfg(test)]
mod fuzz;

/// What a key did to a search. It is never more than one of them: a key either types in the query
/// or runs the keys of the search's target, which can't bind what edits a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    Changed,
    Confirmed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pressed {
    pub(crate) event: Option<Event>,
    pub(crate) handled: Handled,
}

/// An input box that a query is typed in, which says when the query changed and when the search
/// was confirmed or cancelled.
///
/// It finds nothing and doesn't know where it is drawn: its owner searches for the query, however
/// that is done, and owns what comes of it.
///
/// After every public call `query` is the text of the input, which `check_invariants` checks.
#[derive(Debug, Clone)]
pub(crate) struct SearchBox {
    input: InputBox,
    query: String,
    /// The action that confirms the search, when the keys run it.
    confirm: Action,
    /// The action that cancels it, none for a search that its owner is closed around.
    cancel: Option<Action>,
}

impl SearchBox {
    /// Builds a search box with an empty query and `prompt` before it. Fails when the keys of
    /// `config` for `target` can't make key trees.
    pub(crate) fn new(
        config: &Config,
        target: Target,
        prompt: &'static str,
        confirm: Action,
        cancel: Option<Action>,
    ) -> Result<Self> {
        let search = Self {
            input: InputBox::new(config, target, prompt)?,
            query: String::new(),
            confirm,
            cancel,
        };
        search.check_invariants();
        Ok(search)
    }

    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn has_focus(&self) -> bool {
        self.input.has_focus()
    }

    pub(crate) fn set_mode(&mut self, mode: Mode) {
        self.input.set_mode(mode);
        self.check_invariants();
    }

    pub(crate) fn clear(&mut self) {
        self.input.clear();
        self.query.clear();
        self.check_invariants();
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        let result = self.input.set_config(config);
        self.check_invariants();
        result
    }

    /// Feeds `key` to the input box. What it asks of others is left in `requests`, which this
    /// clears first, without the actions that end the search.
    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Pressed {
        let handled = self.input.key_press(key, requests);
        let changed = self.input.write_text(&mut self.query);
        let mut event = changed.then_some(Event::Changed);
        requests.retain(|action| {
            let ended = if *action == self.confirm {
                Event::Confirmed
            } else if Some(action) == self.cancel.as_ref() {
                Event::Cancelled
            } else {
                return true;
            };
            event = Some(ended);
            false
        });
        self.check_invariants();
        Pressed { event, handled }
    }

    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.input.check_invariants();
        assert_eq!(
            self.input.text_box().buffer().rope(),
            self.query.as_str(),
            "the query is read from the input after every key"
        );
    }
}

impl Element for SearchBox {
    fn is_dirty(&self) -> bool {
        self.input.is_dirty()
    }

    fn layout(&self) -> Layout {
        self.input.layout()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.input.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.input.render(rect, canvas);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{
        action::{FindAction, OverlayAction, OverlayKind},
        key::KeyCode,
    };

    fn search_box() -> SearchBox {
        let config = Config::default();
        let find = |action| Action::Overlay(OverlayAction::Find(action));
        let mut search = SearchBox::new(
            &config,
            Target::Overlay(OverlayKind::Find),
            "/ ",
            find(FindAction::Confirm),
            Some(find(FindAction::Close)),
        )
        .unwrap();
        search.set_mode(Mode::Insert);
        search
    }

    fn press(search: &mut SearchBox, code: KeyCode) -> Pressed {
        search.key_press(Key::new(code), &mut Vec::new())
    }

    #[test]
    fn typing_changes_the_query() {
        let mut search = search_box();

        let pressed = press(&mut search, KeyCode::Char('a'));

        assert_eq!(pressed.event, Some(Event::Changed));
        assert_eq!(search.query(), "a");
    }

    #[test]
    fn confirming_is_reported_and_asked_of_nobody_else() {
        let mut search = search_box();
        let mut requests = vec![];

        let pressed = search.key_press(Key::new(KeyCode::Enter), &mut requests);

        assert_eq!(pressed.event, Some(Event::Confirmed));
        assert!(requests.is_empty(), "it is the search box's own");
    }

    #[test]
    fn cancelling_is_reported() {
        let mut search = search_box();

        let pressed = press(&mut search, KeyCode::Esc);

        assert_eq!(pressed.event, Some(Event::Cancelled));
    }
}
