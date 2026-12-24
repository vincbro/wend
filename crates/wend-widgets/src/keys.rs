//! How a key becomes something to do: the tree of key combos of each mode, the commands at its
//! leaves and the [`Keymap`] that walks it one key at a time.
//!
//! A component is given its trees ready-made. It does what a [`Command::TextBox`] says itself and
//! hands the [`CommandId`] of a [`Command::Owner`] back to its owner, which alone knows what it
//! stands for.

use std::collections::HashMap;

use wend_term::event::Key;
use wend_text::Mode;

use crate::text_box::TextBoxAction;

mod keymap;
pub use keymap::Keymap;

/// Names something a key asks of whoever gave a component its keys. The component only hands it
/// back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CommandId(u32);

impl CommandId {
    #[must_use]
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    #[must_use]
    pub const fn index(self) -> u32 {
        self.0
    }
}

/// One thing a key combo does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// What a text box does itself.
    TextBox(TextBoxAction),
    /// What the owner of the keys does.
    Owner(CommandId),
}

/// What a whole combo is bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// What the combo does, in order.
    pub commands: Box<[Command]>,
    /// What it does in a few words, for a list of what may be typed next.
    pub description: &'static str,
}

/// One step of a combo a tree binds: a key, or any character that types itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPattern {
    Key(Key),
    /// Any key that has a `Key::character`, unless the node has a child for the key itself.
    Character,
}

/// A tree of key combos: each key leads to what it is bound to, or to a node of keys that
/// continue the combo. A key is never both, so a combo is done the moment it reaches a leaf.
#[derive(Debug, Clone)]
pub enum KeyTree {
    Leaf(Binding),
    Node {
        children: HashMap<Key, Self>,
        /// Where a key goes that types a character and has no child of its own.
        character: Option<Box<Self>>,
    },
}

impl KeyTree {
    /// A node with no combos.
    #[must_use]
    pub fn new() -> Self {
        Self::Node {
            children: HashMap::new(),
            character: None,
        }
    }

    /// Binds the combo `pattern` to `binding`. `false`, with the tree maybe half grown, when the
    /// combo is empty or collides with another: one is the start of the other, or both are
    /// the same.
    pub fn insert(&mut self, pattern: &[KeyPattern], binding: Binding) -> bool {
        let (
            Some((&first, rest)),
            Self::Node {
                children,
                character,
            },
        ) = (pattern.split_first(), self)
        else {
            return false;
        };
        match first {
            KeyPattern::Key(key) if rest.is_empty() => {
                children.insert(key, Self::Leaf(binding)).is_none()
            }
            KeyPattern::Key(key) => children
                .entry(key)
                .or_insert_with(Self::new)
                .insert(rest, binding),
            KeyPattern::Character if rest.is_empty() => {
                character.replace(Box::new(Self::Leaf(binding))).is_none()
            }
            KeyPattern::Character => character
                .get_or_insert_with(|| Box::new(Self::new()))
                .insert(rest, binding),
        }
    }

    /// Walks `keys` down from this tree, a key that types a character going to the node's
    /// character child when it has none of its own. `None` when a key isn't bound, or the walk
    /// goes on past a leaf.
    #[must_use]
    pub fn get(&self, keys: &[Key]) -> Option<&Self> {
        keys.iter().try_fold(self, |tree, key| match tree {
            Self::Node {
                children,
                character,
            } => children.get(key).or_else(|| {
                key.character()?;
                character.as_deref()
            }),
            Self::Leaf(_) => None,
        })
    }
}

impl Default for KeyTree {
    fn default() -> Self {
        Self::new()
    }
}

/// The key tree of each mode.
#[derive(Debug, Clone, Default)]
pub struct KeyTrees {
    pub normal: KeyTree,
    pub select: KeyTree,
    pub insert: KeyTree,
}

impl KeyTrees {
    #[must_use]
    pub fn get(&self, mode: Mode) -> &KeyTree {
        match mode {
            Mode::Normal => &self.normal,
            Mode::Select => &self.select,
            Mode::Insert => &self.insert,
        }
    }
}

#[cfg(test)]
mod tests {
    use wend_term::event::{KeyCode, Modifiers};

    use super::*;

    fn key(character: char) -> Key {
        Key::new(KeyCode::Char(character))
    }

    fn pattern(character: char) -> KeyPattern {
        KeyPattern::Key(key(character))
    }

    fn control(character: char) -> Key {
        Key {
            code: KeyCode::Char(character),
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
        }
    }

    fn binding(index: u32) -> Binding {
        Binding {
            commands: Box::new([Command::Owner(CommandId::new(index))]),
            description: "",
        }
    }

    fn is_bound_to(tree: Option<&KeyTree>, index: u32) -> bool {
        matches!(tree, Some(KeyTree::Leaf(bound)) if *bound == binding(index))
    }

    fn tree() -> KeyTree {
        let mut tree = KeyTree::new();
        assert!(tree.insert(&[pattern('q')], binding(0)));
        assert!(tree.insert(&[pattern('g'), pattern('s')], binding(1)));
        tree
    }

    #[test]
    fn walk_reaches_a_leaf() {
        assert!(is_bound_to(tree().get(&[key('g'), key('s')]), 1));
    }

    #[test]
    fn walk_stops_on_a_node() {
        assert!(
            matches!(tree().get(&[key('g')]), Some(KeyTree::Node { .. })),
            "a prefix waits for the next key"
        );
    }

    #[test]
    fn unbound_key_is_none() {
        let tree = tree();
        assert!(tree.get(&[key('x')]).is_none(), "nothing binds x");
        assert!(
            tree.get(&[key('g'), key('x')]).is_none(),
            "g binds a node, but not x under it"
        );
    }

    #[test]
    fn walk_past_a_leaf_is_none() {
        assert!(
            tree().get(&[key('q'), key('q')]).is_none(),
            "a leaf ends the combo"
        );
    }

    #[test]
    fn modifiers_make_a_different_key() {
        assert!(
            tree().get(&[control('q')]).is_none(),
            "q is bound, control and q is not"
        );
    }

    #[test]
    fn insert_refuses_colliding_combos() {
        let mut tree = tree();
        assert!(
            !tree.insert(&[pattern('q'), pattern('x')], binding(2)),
            "q is a leaf, nothing continues it"
        );
        assert!(
            !tree.clone().insert(&[pattern('g')], binding(2)),
            "g starts a combo, so it can't be a leaf"
        );
        assert!(!tree.insert(&[], binding(2)), "an empty combo is no combo");
    }

    #[test]
    fn a_character_pattern_catches_the_keys_that_type() {
        let mut tree = tree();
        assert!(tree.insert(&[KeyPattern::Character], binding(2)));

        assert!(is_bound_to(tree.get(&[key('z')]), 2), "z types");
        assert!(
            is_bound_to(tree.get(&[key('q')]), 0),
            "a key with a child of its own doesn't fall back"
        );
        assert!(
            tree.get(&[Key::new(KeyCode::Enter)]).is_none(),
            "enter types no character"
        );
        assert!(
            tree.get(&[control('z')]).is_none(),
            "control makes a command"
        );
        assert!(
            tree.get(&[key('g'), key('z')]).is_none(),
            "g has no character child of its own"
        );
    }

    #[test]
    fn two_character_patterns_collide() {
        let mut tree = KeyTree::new();
        assert!(tree.insert(&[KeyPattern::Character], binding(0)));
        assert!(!tree.insert(&[KeyPattern::Character], binding(0)));
    }
}
