use std::sync::Arc;

use crop::Rope;
use tree_sitter::{InputEdit, Parser, Tree};

use super::{Error, Grammar, Result, rope};

/// The tree of a grammar over the whole text.
#[derive(Clone)]
pub(super) struct Layer {
    grammar: Arc<Grammar>,
    tree: Option<Tree>,
    /// Set when the text changed since the last parse, so the tree doesn't describe it yet.
    is_stale: bool,
}

impl Layer {
    pub(super) fn new(grammar: Arc<Grammar>) -> Self {
        Self {
            grammar,
            tree: None,
            is_stale: true,
        }
    }

    pub(super) fn grammar(&self) -> &Arc<Grammar> {
        &self.grammar
    }

    pub(super) fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    pub(super) fn is_stale(&self) -> bool {
        self.is_stale
    }

    /// Moves the tree along with an edit and marks it stale.
    pub(super) fn edit(&mut self, edit: &InputEdit) {
        if let Some(tree) = &mut self.tree {
            tree.edit(edit);
        }
        self.is_stale = true;
    }

    /// Throws the tree away, for text that was replaced as a whole and has no edit to follow.
    pub(super) fn reset(&mut self) {
        self.tree = None;
        self.is_stale = true;
    }

    /// Parses `rope` if the tree is stale, reading it chunk by chunk so the text is never
    /// copied. The parse reuses every part of the old tree that the edits didn't touch.
    pub(super) fn parse(&mut self, parser: &mut Parser, rope: &Rope) -> Result<()> {
        if !self.is_stale {
            return Ok(());
        }
        parser.set_language(&self.grammar.language)?;
        // The parser is shared by every layer of every buffer, so the ranges of the last parse
        // are still set on it
        parser.set_included_ranges(&[])?;
        let tree = parser
            .parse_with_options(
                &mut |byte, _| rope::text_from(rope, byte),
                self.tree.as_ref(),
                None,
            )
            .ok_or_else(|| Error::ParseStopped(self.grammar.tag.clone()))?;
        self.tree = Some(tree);
        self.is_stale = false;
        Ok(())
    }
}
