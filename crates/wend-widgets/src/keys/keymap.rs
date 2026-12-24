use std::mem;

use wend_term::event::{Key, KeyCode};
use wend_text::Mode;

use super::{Command, KeyTree, KeyTrees};

#[cfg(test)]
mod fuzz;

/// Turns keys into commands, one key at a time, with a key tree for each mode. A character
/// types because the tree binds `<char>`, so nothing here is hard-coded.
///
/// `pending` is the combo so far. It always leads to a node of `pending_mode`'s tree,
/// which is the mode the combo started in.
#[derive(Debug, Clone)]
pub struct Keymap {
    trees: KeyTrees,
    pending: Vec<Key>,
    pending_mode: Mode,
    /// Scratch space for `press_copied`, kept so that its memory is reused.
    copied: Vec<Command>,
}

impl Keymap {
    #[must_use]
    pub fn new(trees: KeyTrees) -> Self {
        Self {
            trees,
            pending: vec![],
            pending_mode: Mode::Normal,
            copied: vec![],
        }
    }

    /// Follows `trees` from now on and drops the combo being typed.
    pub fn set_trees(&mut self, trees: KeyTrees) {
        self.trees = trees;
        self.pending.clear();
        self.check_invariants();
    }

    /// Like `press`, but the commands come out in a vector the keymap lends, so they can be
    /// run while the keymap is free. Give it back with `give_back` for its memory to be reused.
    #[must_use]
    pub fn press_copied(&mut self, mode: Mode, key: Key) -> Vec<Command> {
        let mut copied = mem::take(&mut self.copied);
        copied.clear();
        copied.extend_from_slice(self.press(mode, key));
        copied
    }

    pub fn give_back(&mut self, copied: Vec<Command>) {
        self.copied = copied;
    }

    /// Adds `key` to the combo and returns the commands to run: a leaf's. Empty while the
    /// combo waits for its next key, and after a key nothing binds, which drops the combo.
    ///
    /// A combo started in another mode is dropped first, so a mode change from a command
    /// can't leave it pointing into the wrong tree.
    #[must_use]
    pub fn press(&mut self, mode: Mode, key: Key) -> &[Command] {
        if mode != self.pending_mode {
            self.pending.clear();
            self.pending_mode = mode;
        }
        self.pending.push(key);
        let found = self.trees.get(mode).get(&self.pending);
        if !matches!(found, Some(KeyTree::Node { .. })) {
            self.pending.clear();
        }
        self.check_invariants();
        match found {
            Some(KeyTree::Leaf(binding)) => &binding.commands,
            Some(KeyTree::Node { .. }) | None => &[],
        }
    }

    /// Whether a combo started in `mode` is waiting for its next key.
    #[must_use]
    pub fn is_pending(&self, mode: Mode) -> bool {
        !self.pending.is_empty() && self.pending_mode == mode
    }

    /// Replaces `out` with sorted `(next_key, description)` hints for `mode` and returns the
    /// pending key prefix, or `None` when no multi-key combo is pending.
    pub fn pending_hints<'a>(
        &'a self,
        mode: Mode,
        out: &mut Vec<(Key, &'static str)>,
    ) -> Option<&'a [Key]> {
        out.clear();
        if !self.is_pending(mode) {
            return None;
        }
        let Some(KeyTree::Node { children, .. }) = self.trees.get(mode).get(&self.pending) else {
            return None;
        };
        out.extend(children.iter().map(|(&key, child)| {
            let label = match child {
                KeyTree::Leaf(binding) => binding.description,
                KeyTree::Node { .. } => "+prefix",
            };
            (key, label)
        }));
        out.sort_by_key(|(key, _)| sort_order(*key));
        Some(&self.pending)
    }

    /// Checks the rules every call has to leave the keymap in. Debug builds only.
    ///
    /// # Panics
    ///
    /// When a rule is broken, which is a bug.
    pub fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        if self.pending.is_empty() {
            return;
        }
        assert!(
            matches!(
                self.trees.get(self.pending_mode).get(&self.pending),
                Some(KeyTree::Node { .. })
            ),
            "press drops a combo that is not the start of a longer one, so `pending` leads to a node"
        );
    }
}

/// Deterministic, allocation-free ordering for key-hint display.
fn sort_order(key: Key) -> (bool, bool, bool, u8, u32) {
    let (group, code) = match key.code {
        KeyCode::Char(c) => (0, u32::from(c)),
        KeyCode::Enter => (1, 0),
        KeyCode::Tab => (1, 1),
        KeyCode::Esc => (1, 2),
        KeyCode::Backspace => (1, 3),
    };
    (
        key.modifiers.control,
        key.modifiers.alt,
        key.modifiers.shift,
        group,
        code,
    )
}
