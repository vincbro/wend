//! Drives a keymap over random trees with random keys and modes, and checks its invariants and
//! what it hands back against a walk of the tree (S-INVARIANTS).

use proptest::{collection, prelude::*};
use wend_term::event::{Key, KeyCode, Modifiers};
use wend_text::Mode;

use super::Keymap;
use crate::keys::{Binding, Command, CommandId, KeyPattern, KeyTree, KeyTrees};

/// A few characters and keys, with and without control, so that random combos collide.
fn key() -> impl Strategy<Value = Key> {
    let code = prop_oneof![
        3 => prop_oneof![Just('a'), Just('b'), Just('g'), Just('é')].prop_map(KeyCode::Char),
        1 => prop_oneof![Just(KeyCode::Enter), Just(KeyCode::Esc), Just(KeyCode::Tab)],
    ];
    (code, prop::bool::weighted(0.2)).prop_map(|(code, control)| Key {
        code,
        modifiers: Modifiers {
            control,
            ..Modifiers::default()
        },
    })
}

fn pattern() -> impl Strategy<Value = KeyPattern> {
    prop_oneof![
        4 => key().prop_map(KeyPattern::Key),
        1 => Just(KeyPattern::Character),
    ]
}

/// A tree of the combos, those that collide with one before them left half grown, as `insert`
/// leaves them.
fn tree() -> impl Strategy<Value = KeyTree> {
    collection::vec(collection::vec(pattern(), 1..4), 0..8).prop_map(|combos| {
        let mut tree = KeyTree::new();
        for (index, combo) in combos.iter().enumerate() {
            let command = Command::Owner(CommandId::new(u32::try_from(index).unwrap()));
            let _ = tree.insert(
                combo,
                Binding {
                    commands: vec![command; index % 3].into(),
                    description: "bound",
                },
            );
        }
        tree
    })
}

fn trees() -> impl Strategy<Value = KeyTrees> {
    (tree(), tree(), tree()).prop_map(|(normal, select, insert)| KeyTrees {
        normal,
        select,
        insert,
    })
}

#[derive(Debug, Clone)]
enum Call {
    Press(Mode, Key),
    PressCopied(Mode, Key),
    SetTrees(Box<KeyTrees>),
}

fn call() -> impl Strategy<Value = Call> {
    let mode = || prop_oneof![Just(Mode::Normal), Just(Mode::Select), Just(Mode::Insert)];
    prop_oneof![
        8 => (mode(), key()).prop_map(|(mode, key)| Call::Press(mode, key)),
        4 => (mode(), key()).prop_map(|(mode, key)| Call::PressCopied(mode, key)),
        1 => trees().prop_map(|trees| Call::SetTrees(Box::new(trees))),
    ]
}

/// What the combo so far leads to, kept apart from the keymap.
#[derive(Debug, Default)]
struct Model {
    since_reset: Vec<Key>,
    mode: Option<Mode>,
}

impl Model {
    fn press(&mut self, trees: &KeyTrees, mode: Mode, key: Key) -> Vec<Command> {
        if self.mode != Some(mode) {
            self.since_reset.clear();
            self.mode = Some(mode);
        }
        self.since_reset.push(key);
        let found = trees.get(mode).get(&self.since_reset);
        let commands = match found {
            Some(KeyTree::Leaf(binding)) => binding.commands.to_vec(),
            Some(KeyTree::Node { .. }) | None => vec![],
        };
        if !matches!(found, Some(KeyTree::Node { .. })) {
            self.since_reset.clear();
        }
        commands
    }
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        start in trees(),
        calls in collection::vec(call(), 0..60),
    ) {
        let mut trees = start.clone();
        let mut keymap = Keymap::new(start);
        let mut model = Model::default();
        let mut hints = vec![];
        for call in calls {
            match call {
                Call::Press(mode, key) => {
                    let expected = model.press(&trees, mode, key);
                    prop_assert_eq!(keymap.press(mode, key), &expected[..]);
                }
                Call::PressCopied(mode, key) => {
                    let expected = model.press(&trees, mode, key);
                    let copied = keymap.press_copied(mode, key);
                    prop_assert_eq!(&copied, &expected);
                    keymap.give_back(copied);
                }
                Call::SetTrees(new) => {
                    trees = (*new).clone();
                    model = Model::default();
                    keymap.set_trees(*new);
                }
            }
            keymap.check_invariants();
            for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
                let is_pending = model.mode == Some(mode) && !model.since_reset.is_empty();
                prop_assert_eq!(keymap.is_pending(mode), is_pending);
                let prefix = keymap.pending_hints(mode, &mut hints);
                prop_assert_eq!(prefix, is_pending.then_some(&model.since_reset[..]));
                prop_assert!(is_pending || hints.is_empty());
            }
        }
    }
}
