use wend_text::{Mode, TextAction};

use super::{Bindings, Keys, Overrides};
use crate::{
    config::{Error, Result},
    input::{
        action::{Action, FindAction, OverlayAction, OverlayKind, TextBoxAction},
        key::{Key, KeyCode, KeyTree},
    },
};

/// Who a set of keys is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A text box that binds nothing of its own.
    TextBox,
    Scratch,
    Overlay(OverlayKind),
}

/// The key tree of each mode.
#[derive(Debug, Clone)]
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

/// Fails when escape in one of `trees` doesn't run out, naming the table `table` gives for the
/// mode.
fn check_escape(trees: &KeyTrees, table: impl Fn(&str) -> String) -> Result<()> {
    let escape = [Key::new(KeyCode::Esc)];
    for (mode, tree) in [
        ("normal", &trees.normal),
        ("select", &trees.select),
        ("insert", &trees.insert),
    ] {
        if !tree.get(&escape).is_none_or(runs_out) {
            return Err(Error::EscapeHeld {
                table: table(mode).into(),
            });
        }
    }
    Ok(())
}

impl Keys {
    /// Builds the key tree of each mode for `target`, with `<leader>` resolved: the shared
    /// tables with the target's laid over them. Fails when a combo is bound as a key and also
    /// continued by a longer one.
    pub fn trees(&self, target: Target) -> Result<KeyTrees> {
        let leader = self.leader.0;
        let [normal, select, insert] = self.merged(target);
        Ok(KeyTrees {
            normal: build_tree("normal", &normal, leader)?,
            select: build_tree("select", &select, leader)?,
            insert: build_tree("insert", &insert, leader)?,
        })
    }

    /// Validates that key trees can be built for every target without conflicts.
    pub fn check_all_trees(&self) -> Result<()> {
        for target in [
            Target::TextBox,
            Target::Scratch,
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
        ] {
            self.trees(target)?;
        }
        Ok(())
    }

    /// Builds the key tree of the normal mode of `overlay`, which is all of the keys of an
    /// overlay that has no modes of its own.
    pub fn overlay_tree(&self, overlay: OverlayKind) -> Result<KeyTree> {
        Ok(self.trees(Target::Overlay(overlay))?.normal)
    }

    /// Returns the bindings of the normal, select and insert modes of `target`: the shared
    /// tables with the target's laid over them.
    fn merged(&self, target: Target) -> [Bindings; 3] {
        let overrides = self.overrides(target);
        [
            merged(&self.normal, overrides.map(|table| &table.normal)),
            merged(&self.select, overrides.map(|table| &table.select)),
            merged(&self.insert, overrides.map(|table| &table.insert)),
        ]
    }

    fn overrides(&self, target: Target) -> Option<&Overrides> {
        match target {
            Target::TextBox => None,
            Target::Scratch => Some(&self.scratch),
            Target::Overlay(OverlayKind::Test) => Some(&self.test),
            Target::Overlay(OverlayKind::Command) => Some(&self.command),
            Target::Overlay(OverlayKind::Search) => Some(&self.search),
            Target::Overlay(OverlayKind::Find) => Some(&self.find),
            Target::Overlay(OverlayKind::Diagnostics) => Some(&self.diagnostics),
            Target::Overlay(OverlayKind::Servers) => Some(&self.servers),
            Target::Overlay(OverlayKind::Shell) => Some(&self.shell),
            Target::Overlay(OverlayKind::Trust) => Some(&self.trust),
            Target::Overlay(OverlayKind::Actions) => Some(&self.actions),
            Target::Overlay(OverlayKind::Runners) => Some(&self.runners),
            Target::Overlay(OverlayKind::Permission) => Some(&self.permission),
            Target::Overlay(OverlayKind::Tasks) => Some(&self.tasks),
            Target::Overlay(OverlayKind::Inbox) => Some(&self.inbox),
            Target::Overlay(OverlayKind::Flow) => Some(&self.flow),
            Target::Overlay(OverlayKind::QuickNote) => Some(&self.quick_note),
            Target::Overlay(OverlayKind::Explorer) => Some(&self.explorer),
        }
    }
}

/// Lays `overrides` over `shared`: a combo of the override replaces the shared one, and one
/// bound to no actions removes it.
fn merged(shared: &Bindings, overrides: Option<&Bindings>) -> Bindings {
    let mut bindings = shared.clone();
    for (chord, actions) in overrides.into_iter().flatten() {
        if actions.0.is_empty() {
            bindings.remove(chord);
        } else {
            bindings.insert(chord.clone(), actions.clone());
        }
    }
    bindings
}

fn build_tree(mode: &'static str, bindings: &Bindings, leader: Key) -> Result<KeyTree> {
    let mut tree = KeyTree::new();
    for (chord, actions) in bindings {
        if !tree.insert(&chord.patterns(leader), actions.0.clone()) {
            return Err(Error::Conflict {
                mode,
                chord: chord.to_string().into(),
            });
        }
    }
    Ok(tree)
}

/// Whether an escape that leads to `tree` stops doing anything after a press or two, so that the
/// window it is pressed in gets to close.
fn runs_out(tree: &KeyTree) -> bool {
    let KeyTree::Leaf(actions) = tree else {
        return false;
    };
    actions.iter().all(|action| {
        matches!(
            action,
            Action::TextBox(TextBoxAction::Text(
                TextAction::CollapseSelection | TextAction::Mode(Mode::Normal)
            ))
        )
    })
}

impl Keys {
    /// Fails when the keys of `kind` could trap the user in it. A window closes on an escape
    /// that does nothing, so escape may only be bound to what runs out. The prompt that searches
    /// a text is no layer yet, and has to bind what closes it.
    pub(super) fn check_way_out(&self, name: &'static str, kind: OverlayKind) -> Result<()> {
        // Also finds a collision in the merged keys
        let trees = self.trees(Target::Overlay(kind))?;
        if kind == OverlayKind::Find {
            return self.check_find_closes(name);
        }
        check_escape(&trees, |mode| format!("{name}.{mode}"))
    }

    /// Fails when the shared keys bind escape to something that doesn't run out. It is checked
    /// before any window's keys are, so the mistake is blamed on the table it is in.
    pub(super) fn check_shared_escape(&self) -> Result<()> {
        check_escape(&self.trees(Target::TextBox)?, str::to_owned)
    }

    fn check_find_closes(&self, name: &'static str) -> Result<()> {
        let close = Action::Overlay(OverlayAction::Find(FindAction::Close));
        let merged = self.merged(Target::Overlay(OverlayKind::Find));
        let closes = merged
            .iter()
            .flat_map(|bindings| bindings.values())
            .any(|actions| actions.0.contains(&close));
        if closes {
            Ok(())
        } else {
            Err(Error::NoWayOut { overlay: name })
        }
    }
}
