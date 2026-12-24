//! The editor's actions as the commands a component is given, and back.
//!
//! A component hands back a [`CommandId`] for what isn't its own to do. The ids come from one
//! list of every action that was ever bound, which only grows, so an id stands for the same
//! action for as long as the process runs and no owner of keys keeps a list of its own.

use std::sync::{Mutex, MutexGuard, PoisonError};

use az::SaturatingAs;
use wend_widgets::keys::{Command, CommandId};

use crate::input::action::Action;

#[cfg(test)]
mod fuzz;

/// The actions that ids stand for, an id being the place of its action.
static BOUND: Mutex<Vec<Action>> = Mutex::new(Vec::new());

/// The command that binds `action`.
pub(crate) fn command(action: &Action) -> Command {
    match action {
        Action::TextBox(action) => Command::TextBox(*action),
        Action::Editor(_) | Action::Scratch(_) | Action::Overlay(_) => {
            Command::Owner(id_of(action))
        }
    }
}

/// The action `command` was made from.
pub(crate) fn action(command: Command) -> Action {
    match command {
        Command::TextBox(action) => Action::TextBox(action),
        Command::Owner(id) => action_of(id),
    }
}

/// The action `id` stands for.
pub(crate) fn action_of(id: CommandId) -> Action {
    let bound = bound();
    let index: usize = id.index().saturating_as();
    bound
        .get(index)
        .cloned()
        .expect("an id is only made by `command`, which keeps its action")
}

fn id_of(action: &Action) -> CommandId {
    let mut bound = bound();
    let index = bound
        .iter()
        .position(|known| known == action)
        .unwrap_or_else(|| {
            bound.push(action.clone());
            bound.len() - 1
        });
    CommandId::new(index.saturating_as())
}

fn bound() -> MutexGuard<'static, Vec<Action>> {
    // A push is all that is ever done under the lock, so a panic elsewhere leaves the list whole
    BOUND.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use wend_term::event::{Key, KeyCode, Modifiers};
    use wend_text::{
        Mode, TextAction,
        text::{Direction, Motion},
    };
    use wend_widgets::keys::{KeyTree, Keymap};

    use super::*;
    use crate::{
        config::{Config, Target},
        input::action::{EditorAction, OverlayKind, ScratchAction, TextBoxAction},
    };

    fn key(character: char) -> Key {
        Key::new(KeyCode::Char(character))
    }

    fn modified(character: char, modifiers: Modifiers) -> Key {
        Key {
            code: KeyCode::Char(character),
            modifiers,
        }
    }

    fn control(character: char) -> Key {
        modified(
            character,
            Modifiers {
                control: true,
                ..Modifiers::default()
            },
        )
    }

    fn keymap(target: Target) -> Keymap {
        Keymap::new(Config::default().keys.trees(target).unwrap())
    }

    /// What the default keys of a text box bind `keys` to in `mode`.
    fn actions(mode: Mode, keys: &[Key]) -> Vec<Action> {
        let trees = Config::default().keys.trees(Target::TextBox).unwrap();
        match trees.get(mode).get(keys) {
            Some(KeyTree::Leaf(binding)) => binding.commands.iter().copied().map(action).collect(),
            other => panic!("{keys:?} in {mode:?} is no leaf: {other:?}"),
        }
    }

    fn pressed(keymap: &mut Keymap, mode: Mode, key: Key) -> Vec<Action> {
        keymap
            .press(mode, key)
            .iter()
            .copied()
            .map(action)
            .collect()
    }

    #[test]
    fn a_command_stands_for_the_action_it_was_made_from() {
        let bound = [
            Action::Editor(EditorAction::Quit),
            Action::Editor(EditorAction::Shell("ls".into())),
            Action::Scratch(ScratchAction::Save(None)),
            Action::TextBox(TextBoxAction::Find),
        ];
        for bound in &bound {
            assert_eq!(&action(command(bound)), bound);
        }
        assert_eq!(command(&bound[0]), command(&bound[0]), "it keeps its id");
        assert_ne!(command(&bound[0]), command(&bound[1]));
    }

    #[test]
    fn v_toggles_between_normal_and_select() {
        assert!(matches!(
            actions(Mode::Normal, &[key('v')])[..],
            [Action::TextBox(TextBoxAction::Text(TextAction::Mode(
                Mode::Select
            )))]
        ));
        assert!(matches!(
            actions(Mode::Select, &[key('v')])[..],
            [Action::TextBox(TextBoxAction::Text(TextAction::Mode(
                Mode::Normal
            )))]
        ));
    }

    #[test]
    fn g_starts_a_combo() {
        let trees = Config::default().keys.trees(Target::TextBox).unwrap();
        assert!(matches!(
            trees.get(Mode::Normal).get(&[key('g')]),
            Some(KeyTree::Node { .. })
        ));
        assert!(matches!(
            actions(Mode::Normal, &[key('g'), key('e')])[..],
            [Action::TextBox(TextBoxAction::Text(TextAction::Motion(
                Motion::File(Direction::Forward)
            )))]
        ));
    }

    #[test]
    fn o_opens_a_line_then_inserts() {
        assert!(matches!(
            actions(Mode::Normal, &[key('o')])[..],
            [
                Action::TextBox(TextBoxAction::Text(TextAction::OpenLine)),
                Action::TextBox(TextBoxAction::Text(TextAction::Mode(Mode::Insert)))
            ]
        ));
    }

    #[test]
    fn combo_waits_then_runs() {
        let mut keymap = keymap(Target::TextBox);
        assert!(keymap.press(Mode::Normal, key('g')).is_empty(), "g waits");
        assert!(matches!(
            pressed(&mut keymap, Mode::Normal, key('s'))[..],
            [Action::TextBox(TextBoxAction::Text(TextAction::Motion(
                Motion::File(Direction::Backward)
            )))]
        ));
        assert!(
            matches!(
                pressed(&mut keymap, Mode::Normal, key('h'))[..],
                [Action::TextBox(TextBoxAction::Text(TextAction::Motion(
                    Motion::Horizontal(Direction::Backward)
                )))]
            ),
            "the finished combo is gone, h starts fresh"
        );
    }

    #[test]
    fn unbound_key_drops_the_combo() {
        let mut keymap = keymap(Target::TextBox);
        assert!(keymap.press(Mode::Normal, key('g')).is_empty(), "g waits");
        assert!(
            keymap.press(Mode::Normal, key('z')).is_empty(),
            "normal mode doesn't type"
        );
        assert!(
            matches!(
                pressed(&mut keymap, Mode::Normal, key('h'))[..],
                [Action::TextBox(TextBoxAction::Text(TextAction::Motion(
                    Motion::Horizontal(Direction::Backward)
                )))]
            ),
            "h isn't read as g h"
        );
    }

    #[test]
    fn mode_change_drops_the_combo() {
        let mut keymap = keymap(Target::TextBox);
        assert!(keymap.press(Mode::Normal, key('g')).is_empty(), "g waits");
        assert!(
            matches!(
                pressed(&mut keymap, Mode::Insert, key('s'))[..],
                [Action::TextBox(TextBoxAction::Text(
                    TextAction::InsertTyped
                ))]
            ),
            "s types instead of finishing g s"
        );
    }

    #[test]
    fn insert_types_unbound_characters() {
        let mut keymap = keymap(Target::TextBox);
        assert!(matches!(
            pressed(&mut keymap, Mode::Insert, key('h'))[..],
            [Action::TextBox(TextBoxAction::Text(
                TextAction::InsertTyped
            ))]
        ));
        assert!(
            keymap.press(Mode::Insert, control('h')).is_empty(),
            "a control key is a command, not text"
        );
    }

    #[test]
    fn normal_drops_unbound_characters() {
        let mut keymap = keymap(Target::TextBox);
        assert!(
            keymap.press(Mode::Normal, key('z')).is_empty(),
            "normal mode doesn't type"
        );
    }

    #[test]
    fn a_key_nothing_of_an_overlay_binds_does_nothing() {
        let mut keymap = keymap(Target::Overlay(OverlayKind::Test));
        assert_eq!(keymap.press(Mode::Normal, key('z')), []);
    }

    #[test]
    fn insert_binds_characters_to_typing() {
        assert!(
            matches!(
                actions(Mode::Insert, &[key('h')])[..],
                [Action::TextBox(TextBoxAction::Text(
                    TextAction::InsertTyped
                ))]
            ),
            "the config types it"
        );
    }

    /// Cases the fuzz tests of the keymaps once failed on: the first key of a combo, held with
    /// a modifier, is another key.
    #[test]
    fn a_modified_key_does_not_start_the_combo_of_the_plain_one() {
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        let mut overlay = keymap(Target::Overlay(OverlayKind::Test));
        assert_eq!(overlay.press(Mode::Normal, modified('g', alt)), []);
        assert!(
            !overlay.is_pending(Mode::Normal),
            "alt and g waits for nothing"
        );

        let mut text_box = keymap(Target::TextBox);
        assert_eq!(text_box.press(Mode::Normal, control('g')), []);
        assert!(!text_box.is_pending(Mode::Normal), "nor does control and g");
    }
}
