//! Drives a keymap built from the default keys of every target with random keys, and checks what
//! it hands back against the leaf of the tree, and that every command of a leaf stands for an
//! action of the config (S-INVARIANTS).

use proptest::{collection, prelude::*, sample};
use wend_text::Mode;
use wend_widgets::keys::{Command, KeyTree, KeyTrees, Keymap};

use crate::{
    config::{Config, Target},
    input::{
        action::{Action, OverlayKind},
        key::Key,
    },
    text_box::fuzz::key,
};

const BOXES: [Target; 2] = [Target::TextBox, Target::Scratch];

/// An overlay reads only its normal keys.
const OVERLAYS: [Target; 16] = [
    Target::Overlay(OverlayKind::Test),
    Target::Overlay(OverlayKind::Command),
    Target::Overlay(OverlayKind::Search),
    Target::Overlay(OverlayKind::Find),
    Target::Overlay(OverlayKind::Diagnostics),
    Target::Overlay(OverlayKind::Servers),
    Target::Overlay(OverlayKind::Shell),
    Target::Overlay(OverlayKind::Trust),
    Target::Overlay(OverlayKind::Actions),
    Target::Overlay(OverlayKind::Runners),
    Target::Overlay(OverlayKind::Permission),
    Target::Overlay(OverlayKind::Tasks),
    Target::Overlay(OverlayKind::Inbox),
    Target::Overlay(OverlayKind::Flow),
    Target::Overlay(OverlayKind::QuickNote),
    Target::Overlay(OverlayKind::Explorer),
];

fn mode() -> impl Strategy<Value = Mode> {
    prop_oneof![Just(Mode::Normal), Just(Mode::Select), Just(Mode::Insert)]
}

fn default_trees(target: Target) -> KeyTrees {
    Config::default().keys.trees(target).unwrap()
}

fn drive(trees: &KeyTrees, presses: Vec<(Mode, Key)>) -> Result<(), TestCaseError> {
    let mut keymap = Keymap::new(trees.clone());
    let mut since_reset: Vec<Key> = vec![];
    let mut last_mode = Mode::Normal;
    for (mode, key) in presses {
        if mode != last_mode {
            since_reset.clear();
            last_mode = mode;
        }
        since_reset.push(key);
        let expected = match trees.get(mode).get(&since_reset) {
            Some(KeyTree::Leaf(binding)) => Some(binding.commands.to_vec()),
            _ => None,
        };
        let ran = keymap.press(mode, key).to_vec();
        keymap.check_invariants();
        if let Some(commands) = expected {
            prop_assert_eq!(&ran, &commands, "a leaf hands back its commands");
            for command in ran {
                let action = super::action(command);
                prop_assert_eq!(super::command(&action), command);
                prop_assert_eq!(
                    matches!(command, Command::TextBox(_)),
                    matches!(action, Action::TextBox(_)),
                    "a box is handed back only what it can't do itself"
                );
            }
            since_reset.clear();
        } else {
            prop_assert!(ran.is_empty(), "a node or an unbound key runs nothing");
            if !keymap.is_pending(mode) {
                since_reset.clear();
            }
        }
    }
    Ok(())
}

proptest! {
    #[test]
    fn no_sequence_of_keys_breaks_a_box(
        target in sample::select(&BOXES[..]),
        presses in collection::vec((mode(), key()), 0..60),
    ) {
        drive(&default_trees(target), presses)?;
    }

    #[test]
    fn no_sequence_of_keys_breaks_an_overlay(
        target in sample::select(&OVERLAYS[..]),
        keys in collection::vec(key(), 0..60),
    ) {
        let presses = keys.into_iter().map(|key| (Mode::Normal, key)).collect();
        drive(&default_trees(target), presses)?;
    }
}
