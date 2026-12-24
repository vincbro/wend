use wend_term::{
    canvas::{Canvas, Element},
    frame::Rect,
};
use wend_text::{
    TextAction,
    buffer::Buffer,
    text::{Motion, Text, TextSettings},
};
use wend_ui::Handled;
use wend_widgets::keys::{Command, Keymap};

use crate::{
    commands,
    config::{Config, Target},
    input::{
        action::{Action, OverlayKind, TextBoxAction},
        key::Key,
    },
};

pub(crate) mod annotations;
use annotations::Annotations;
mod error;
pub use error::{Error, Result};
mod find;
use find::FindPrompt;
#[cfg(test)]
pub(crate) mod fuzz;
pub(crate) mod hover_box;
pub(crate) mod input_box;
mod search;
use search::Searching;
pub(crate) mod search_box;
mod styled;
mod units;
pub(crate) use styled::StyledText;

impl From<&Config> for TextSettings {
    /// The tab width of `[text]` and the margin of `[scroll]`, the only settings a text reads.
    fn from(config: &Config) -> Self {
        Self {
            tab_width: config.text.tab_width,
            scroll_margin: config.scroll.margin,
        }
    }
}

/// A [`Text`] that answers keys, searches itself and shows what is said of it. On top of the
/// text it holds what a text knows nothing of:
///
/// - the keys of who it is for and the combo being typed, so each text box answers to its own
///   keys,
/// - the query, the matches and the prompt that a search is typed in,
/// - the annotations, and the box next to the cursor that says them.
///
/// The text is reached through [`TextBox::text`] and [`TextBox::text_mut`]. While the prompt is
/// open it holds the keys, and the viewpoint it goes back to is kept. A frozen box has no prompt
/// open, and what is covered of the text is exactly the rows of the prompt. It shows no box next
/// to the cursor while what that says is lent to its owner, and the underlines the annotations
/// ask for are the `PaintSource::Problems` layer of its text.
///
/// A change made to the text through [`TextBox::text_mut`] is not seen by the prompt or by the
/// box that is lent: what ends the loan, a new buffer, an action and a new config, is done
/// by the methods of the box. Nor is it seen by the underlines: a text that is replaced forgets
/// them, and the box paints them again only when it did the replacing (`open_buffer`, `update`
/// and a revert), so `text_mut().update(..)` or `text_mut().revert()` leaves the text with none
/// until what is said of it is said again.
#[derive(Debug, Clone)]
pub struct TextBox {
    text: Text,
    keymap: Keymap,
    /// Who the keys are for, kept to build them again when the config changes.
    target: Target,
    /// The settings the prompt and the box next to the cursor are made from, and what is shown
    /// of the annotations.
    config: Config,
    /// The prompt that searches the text, while it is open.
    find: Option<Box<FindPrompt>>,
    searching: Searching,
    annotations: Annotations,
}

impl TextBox {
    /// Fails when the keys of `config` for `target` can't make key trees.
    pub fn new(rect: Rect, config: &Config, target: Target) -> Result<Self> {
        Ok(Self {
            text: Text::new(rect, TextSettings::from(config)),
            keymap: Keymap::new(config.keys.trees(target)?),
            target,
            config: config.clone(),
            find: None,
            searching: Searching::default(),
            annotations: Annotations::default(),
        })
    }

    /// The text the box edits and draws.
    #[must_use]
    pub fn text(&self) -> &Text {
        &self.text
    }

    /// The text the box edits and draws, to change it.
    pub fn text_mut(&mut self) -> &mut Text {
        &mut self.text
    }

    /// Does what `action` says to the text, or searches it. The action ends the loan of the box
    /// next to the cursor, which was for the text as it was.
    pub fn perform(&mut self, action: TextBoxAction) {
        match action {
            TextBoxAction::Text(_) | TextBoxAction::Match(_) | TextBoxAction::Find
                if self.text.is_frozen() => {}
            TextBoxAction::Text(action) => {
                self.leave_hover();
                let version = self.text.buffer().version();
                self.text.perform(action);
                // A revert that replaces the text makes the text forget the underlines of the old
                // one, and one that leaves it as it is leaves them where the text moved them
                if matches!(action, TextAction::Revert) {
                    self.paint_underlines_if_replaced(version);
                }
            }
            TextBoxAction::Match(direction) => {
                self.leave_hover();
                self.select_match(direction);
            }
            TextBoxAction::Find => {
                self.leave_hover();
                self.open_find();
            }
        }
        self.check_invariants();
    }

    /// Shows `new_buffer` from its start and returns the buffer shown until now, see
    /// [`Text::open_buffer`]. The box that was lent for the old text is taken back.
    pub fn open_buffer(&mut self, new_buffer: Buffer) -> Buffer {
        self.end_hover();
        let old = self.text.open_buffer(new_buffer);
        // What is said of the text stays said, and the text forgot where it was underlined
        self.paint_underlines();
        self.check_invariants();
        old
    }

    /// Takes in the file's new contents, see [`Text::update`]. What is said of the text stays
    /// said, and is underlined in the new text as it was in the old.
    ///
    /// # Errors
    ///
    /// Where [`Text::update`] fails.
    pub fn update(&mut self, bytes: &[u8]) -> Result<()> {
        let version = self.text.buffer().version();
        let result = self.text.update(bytes);
        // Text that was not replaced (the same, the bytes of a file that is not valid, a box that
        // has edits that are kept) leaves the underlines where the text moved them
        self.paint_underlines_if_replaced(version);
        self.check_invariants();
        Ok(result?)
    }

    /// Makes the box ignore everything that would change how it is drawn, see
    /// [`Text::set_frozen`], and close the prompt.
    pub fn set_frozen(&mut self, is_frozen: bool) {
        if is_frozen {
            self.close_find();
        }
        self.text.set_frozen(is_frozen);
        self.check_invariants();
    }

    /// Feeds `key` to the text box's keys and runs the actions of the text box's own group. The
    /// others are added to `requests` for their owners to run, which this clears first.
    ///
    /// The key is ignored when it left the mode and the selection as they were, was no part of a
    /// combo and asked nothing of the owner, which is how an owner knows that an escape is its
    /// to use.
    pub fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Handled {
        requests.clear();
        self.text.mark_dirty();
        if self.is_finding() {
            self.find_key_press(key, requests);
            self.check_invariants();
            return Handled::Consumed;
        }
        let before = (self.text.mode(), self.text.selection());
        let was_pending = self.keymap.is_pending(before.0);
        // The keymap stays borrowed while it is read, so the commands are copied out first, so
        // the text box can run them
        let pressed = self.keymap.press_copied(before.0, key);
        for &command in &pressed {
            match command {
                Command::TextBox(_) if self.text.is_frozen() => {}
                Command::TextBox(TextBoxAction::Text(TextAction::InsertTyped)) => {
                    self.insert_typed(key);
                }
                Command::TextBox(TextBoxAction::Text(TextAction::FindTyped)) => {
                    self.move_to_typed(key, Motion::Find);
                }
                Command::TextBox(TextBoxAction::Text(TextAction::TillTyped)) => {
                    self.move_to_typed(key, Motion::Till);
                }
                Command::TextBox(action) => self.perform(action),
                Command::Owner(id) => requests.push(commands::action_of(id)),
            }
        }
        self.keymap.give_back(pressed);
        self.check_invariants();
        let mode = self.text.mode();
        let is_unchanged = before == (mode, self.text.selection());
        let is_combo = was_pending || self.keymap.is_pending(mode);
        if is_unchanged && !is_combo && requests.is_empty() {
            Handled::Ignored
        } else {
            Handled::Consumed
        }
    }

    /// Whether a combo is waiting for its next key.
    pub(crate) fn is_combo_pending(&self) -> bool {
        self.keymap.is_pending(self.text.mode())
    }

    /// Replaces `out` with the sorted `(next_key, description)` hints for the active combo prefix
    /// and returns the pending prefix slice, or `None` when no multi-key combo is pending.
    pub(crate) fn pending_hints<'a>(
        &'a self,
        out: &mut Vec<(Key, &'static str)>,
    ) -> Option<&'a [Key]> {
        self.keymap.pending_hints(self.text.mode(), out)
    }

    /// Follows the tab width, the scroll margin, the keys and what is shown of the annotations of
    /// `config` from the next frame on, the prompt's too while it is open. A config that fails
    /// leaves the text box as it was.
    pub fn set_config(&mut self, config: &Config) -> Result<()> {
        let trees = config.keys.trees(self.target)?;
        if self.find.is_some() {
            config.keys.trees(Target::Overlay(OverlayKind::Find))?;
        }
        if let Some(find) = self.find.as_deref_mut() {
            find.set_config(config)?;
        }
        self.text.set_settings(TextSettings::from(config));
        self.keymap.set_trees(trees);
        self.config.clone_from(config);
        // The box next to the cursor was built from the old config, and what of the annotations
        // is shown is the config's to say
        self.annotations.forget_hover();
        self.show_annotations();
        self.check_invariants();
        Ok(())
    }

    /// Checks the rules of the text, of the keys, of the prompt and of the annotations. Debug
    /// builds only.
    pub(crate) fn check_invariants(&self) {
        self.text.check_invariants();
        self.keymap.check_invariants();
        if !cfg!(debug_assertions) {
            return;
        }
        self.annotations.check_invariants();
        assert!(
            !self.text.is_frozen() || self.find.is_none(),
            "freezing closes the prompt, and a frozen box opens none"
        );
        assert_eq!(
            self.text.covered_rows(),
            self.find.as_ref().map_or(0, |find| find.height()),
            "the prompt covers the rows it takes, and none while it is closed"
        );
        if let Some(find) = &self.find {
            find.check_invariants();
        }
    }

    /// Ends the loan of the box next to the cursor, for an action that moves on from what it says.
    fn leave_hover(&mut self) {
        self.text.mark_dirty();
        self.end_hover();
    }

    /// Inserts the character `key` types, nothing for a key that types none.
    fn insert_typed(&mut self, key: Key) {
        if let Some(character) = key.character() {
            self.text.insert(character);
        }
    }

    /// Does the motion that goes to a character with the one `key` types.
    fn move_to_typed(&mut self, key: Key, motion: fn(char) -> Motion) {
        if let Some(character) = key.character() {
            self.perform(TextBoxAction::Text(TextAction::Motion(motion(character))));
        }
    }
}

impl Element for TextBox {
    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.text.rows(cols, max)
    }

    fn is_dirty(&self) -> bool {
        self.text.is_dirty()
    }

    /// Draws the text, then over it the box next to the cursor, then the prompt.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.render_painted(rect, canvas, |_| {});
    }
}

impl TextBox {
    /// Draws what `render` does, but gives `paint` the text once it is laid out, to set the layers
    /// of paints that are made of what is in view (`Text::visible_bytes`), such as the words of
    /// a syntax. They are drawn in this frame.
    pub(crate) fn render_painted(
        &mut self,
        rect: Rect,
        canvas: &mut Canvas<'_>,
        paint: impl FnOnce(&mut Text),
    ) {
        let cursor = self.text.lay_out(rect);
        paint(&mut self.text);
        // What is in view is known now, and what is drawn of the matches is of that
        self.highlight_matches();
        self.text.draw(rect, cursor, canvas);
        let at = cursor.filter(|_| !self.text.is_frozen());
        self.render_annotations(at, canvas);
        self.render_find(canvas);
    }

    /// The box as an element that runs `paint` on its text when it is drawn, see
    /// `render_painted`.
    pub(crate) fn painted<F: FnMut(&mut Text)>(&mut self, paint: F) -> Painted<'_, F> {
        Painted {
            text_box: self,
            paint,
        }
    }
}

/// A text box drawn with `paint` run on its text between laying it out and drawing it, so a layer
/// of paints that comes from what is in view is the one that is drawn.
pub(crate) struct Painted<'a, F> {
    text_box: &'a mut TextBox,
    paint: F,
}

impl<F: FnMut(&mut Text)> Element for Painted<'_, F> {
    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.text_box.rows(cols, max)
    }

    fn is_dirty(&self) -> bool {
        self.text_box.is_dirty()
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.text_box.render_painted(rect, canvas, &mut self.paint);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::error::Error as _;

    use toml_edit::de;
    use wend_term::frame::{Area, Frame};
    use wend_text::{
        Mode,
        text::{Direction, Motion, Selection, testing},
    };

    use super::*;
    use crate::probe;

    /// A text box `cols` columns wide and `rows` tall that shows `text`.
    pub(crate) fn text_box(text: &str, cols: u16, rows: u16) -> TextBox {
        let mut text_box = TextBox::new(
            Rect::new(0, 0, Area::new(cols, rows)),
            &Config::default(),
            Target::TextBox,
        )
        .unwrap();
        text_box.open_buffer(Buffer::from(text));
        text_box
    }

    /// Renders the text box into a frame that is exactly as big as it is.
    pub(crate) fn rendered(text_box: &mut TextBox) -> Frame {
        let rect = text_box.text().rect();
        let mut frame = Frame::new(rect.area, None);
        let theme = probe::theme();
        text_box.render(rect, &mut Canvas::root(&mut frame, &theme));
        frame
    }

    /// Every action a user can reach in a text box, to run on a box and its read-only twin.
    fn every_action() -> Vec<TextBoxAction> {
        let mut actions: Vec<_> = testing::every_action()
            .into_iter()
            .map(TextBoxAction::Text)
            .collect();
        actions.push(TextBoxAction::Find);
        actions.extend([Direction::Backward, Direction::Forward].map(TextBoxAction::Match));
        actions
    }

    #[test]
    fn a_read_only_box_refuses_exactly_what_changes_the_text_of_its_twin() {
        for action in every_action() {
            for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
                let mut twin = text_box("one\ntwo words\nthree", 20, 5);
                twin.perform(TextBoxAction::Text(TextAction::Motion(Motion::Vertical(
                    Direction::Forward,
                ))));
                twin.text_mut().set_mode(mode);
                let mut read_only = twin.clone();
                read_only.text_mut().set_read_only(true);
                let before = read_only.text().buffer().rope().to_string();

                twin.perform(action);
                read_only.perform(action);
                let after = twin.text().buffer().rope().to_string();
                let changed = after != before;

                assert_eq!(
                    read_only.text().buffer().rope().to_string(),
                    before,
                    "{action:?} in {mode:?} changed the text of a read-only box"
                );
                assert!(
                    changed
                        || (read_only.text().mode(), read_only.text().selection())
                            == (twin.text().mode(), twin.text().selection()),
                    "{action:?} in {mode:?} changes no text, so it is not refused"
                );
            }
        }
    }

    #[test]
    fn a_frozen_box_does_not_move_and_shows_no_cursor_until_it_is_thawed() {
        let mut text_box = text_box("one\ntwo", 20, 5);
        text_box.set_frozen(true);

        for action in every_action() {
            text_box.perform(action);
        }
        let frame = rendered(&mut text_box);

        assert_eq!(text_box.text().buffer().rope().to_string(), "one\ntwo");
        assert_eq!(
            (text_box.text().mode(), text_box.text().selection().head()),
            (Mode::Normal, 0)
        );
        assert!(!text_box.is_finding(), "find is ignored too");
        assert_eq!(frame.cursor(), None);
        assert!(
            frame
                .iter()
                .all(|(_, cell)| probe::cursor(cell).is_none() && !probe::is_on_line(cell)),
            "nothing of the selection is drawn"
        );

        text_box.set_frozen(false);
        text_box.perform(TextBoxAction::Text(TextAction::Motion(Motion::Vertical(
            Direction::Forward,
        ))));
        assert_eq!(text_box.text().selection().head(), 4, "it moves again");
    }

    #[test]
    fn a_config_sets_the_tab_width() {
        let mut text_box = text_box("\tx", 20, 5);
        text_box.text_mut().restore_selection(Selection::point(1));
        let column = |text_box: &mut TextBox| text_box.text_mut().cursor_position().unwrap().col;
        assert_eq!(column(&mut text_box), 4, "a tab is 4 wide");

        let mut config = Config::default();
        config.text.tab_width = 2.try_into().unwrap();
        text_box.set_config(&config).unwrap();
        assert_eq!(column(&mut text_box), 2, "a tab is 2 wide");
    }

    #[test]
    fn the_default_settings_are_the_default_configs() {
        assert_eq!(
            TextSettings::from(&Config::default()),
            TextSettings::default()
        );
    }

    #[test]
    fn settings_are_made_from_the_tab_width_and_the_margin_of_a_config() {
        let config = Config::parse("scroll = { margin = 3 }\n[text]\ntab_width = 2\n").unwrap();
        let settings = TextSettings::from(&config);
        assert_eq!(settings.tab_width.get(), 2);
        assert_eq!(settings.scroll_margin, 3);
    }

    #[test]
    fn a_config_reaches_the_text() {
        let mut text_box = text_box("abc", 20, 5);
        assert_eq!(text_box.text().settings(), TextSettings::default());

        let config = Config::parse("scroll = { margin = 1 }\n[text]\ntab_width = 8\n").unwrap();
        text_box.set_config(&config).unwrap();
        assert_eq!(text_box.text().settings(), TextSettings::from(&config));

        let rect = Rect::new(0, 0, Area::new(20, 5));
        let other = Config::parse("scroll = { margin = 3 }\n").unwrap();
        let text_box = TextBox::new(rect, &other, Target::TextBox).unwrap();
        assert_eq!(
            text_box.text().settings().scroll_margin,
            3,
            "a new box starts with the settings of the config it is made with"
        );
    }

    #[test]
    fn a_config_that_fails_leaves_the_settings_as_they_were() {
        let mut text_box = text_box("abc", 20, 5);
        let before = text_box.text().settings();

        let mut bad = Config::default();
        bad.text.tab_width = 2.try_into().unwrap();
        // A key that is a combo of its own and the start of a longer one
        bad.keys.normal = de::from_str("g = \"quit\"\n\"g a\" = \"quit\"\n").unwrap();
        assert!(text_box.set_config(&bad).is_err(), "the keys conflict");
        assert_eq!(
            text_box.text().settings(),
            before,
            "so the text is as it was"
        );
    }

    #[test]
    fn a_config_error_keeps_its_cause_as_the_source() {
        let mut text_box = text_box("abc", 20, 5);
        let mut bad = Config::default();
        bad.keys.normal = de::from_str("g = \"quit\"\n\"g a\" = \"quit\"\n").unwrap();

        let error = text_box.set_config(&bad).unwrap_err();

        let cause = error
            .source()
            .expect("what made the config invalid is the source of the error");
        assert_eq!(error.to_string(), "config is invalid");
        assert_ne!(cause.to_string(), error.to_string(), "and it says more");
        let rect = Rect::new(0, 0, Area::new(20, 5));
        let from_new = TextBox::new(rect, &bad, Target::TextBox).unwrap_err();
        assert!(from_new.source().is_some(), "as it does from `new`");
    }
}
