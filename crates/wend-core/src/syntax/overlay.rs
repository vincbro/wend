use std::{iter::Peekable, mem, ops, sync::Arc, vec::Drain};

use crop::Rope;
use tree_sitter::{InputEdit, Node, Parser, Range, Tree};

use super::{Error, Grammar, Result, rope};

/// The trees of one grammar over the nodes of the text that it parses, one tree for each node.
///
/// Each node is a text of its own to the grammar. The inline parts of two Markdown paragraphs are
/// two trees, so an emphasis can't start in one and end in the other.
///
/// After every call the parts come in the order of the text and don't overlap, and trees that
/// aren't stale have no part that is. `check_invariants` checks them.
pub(super) struct Trees {
    parts: Vec<Part>,
    /// Where `parse` builds the next parts, kept so that a parse doesn't allocate.
    next: Vec<Part>,
    /// Set when the text changed since the last parse, so the parts may not be of the nodes
    /// there are now.
    is_stale: bool,
}

/// The tree of one node.
#[derive(Clone)]
struct Part {
    tree: Tree,
    /// The text of the node the tree is of, moved along with the edits since.
    start: usize,
    end: usize,
    /// The stretches the tree was parsed over, counted from `start`, so that edits before the
    /// node leave them as they are.
    ranges: Box<[ops::Range<usize>]>,
    /// Set when an edit touched the text of the tree, so it has to be parsed again.
    is_stale: bool,
}

impl Trees {
    pub(super) fn new() -> Self {
        Self {
            parts: vec![],
            next: vec![],
            is_stale: true,
        }
    }

    /// Whether the nodes have to be found again, for the trees to be brought up to date.
    pub(super) fn is_stale(&self) -> bool {
        self.is_stale
    }

    /// Moves the trees along with an edit. A tree that the edit touches or reaches the edge of
    /// has to be parsed again, one before it is as it was and one after it only moves.
    pub(super) fn edit(&mut self, edit: &InputEdit) {
        for part in &mut self.parts {
            if part.end < edit.start_byte {
                continue;
            }
            part.is_stale |= part.start <= edit.old_end_byte;
            part.tree.edit(edit);
            part.start = moved(part.start, edit);
            part.end = moved(part.end, edit);
        }
        self.is_stale = true;
    }

    /// Throws the trees away, for text that was replaced as a whole and has no edit to follow.
    pub(super) fn reset(&mut self) {
        self.parts.clear();
        self.is_stale = true;
    }

    /// Whether there is no tree.
    pub(super) fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Drops the trees of a grammar that isn't there, which leaves nothing to parse.
    pub(super) fn clear(&mut self) {
        self.parts.clear();
        self.is_stale = false;
    }

    /// The trees that are of text from `bytes`, which are the ones to highlight it from.
    pub(super) fn trees_touching(&self, bytes: &ops::Range<usize>) -> impl Iterator<Item = &Tree> {
        let first = self.parts.partition_point(|part| part.end <= bytes.start);
        let end = bytes.end;
        self.parts[first..]
            .iter()
            .take_while(move |part| part.start < end)
            .map(|part| &part.tree)
    }

    /// Parses `rope` with `grammar` over the nodes that `nodes` adds, in the order they come: a
    /// tree that is up to date for the same node is kept, and any other node gets a tree made
    /// from nothing. `ranges` is scratch space.
    pub(super) fn parse(
        &mut self,
        parser: &mut Parser,
        rope: &Rope,
        grammar: &Grammar,
        ranges: &mut Vec<Range>,
        nodes: impl FnOnce(&mut OverlayParse<'_>) -> Result<()>,
    ) -> Result<()> {
        parser.set_language(&grammar.language)?;
        self.next.clear();
        let Self { parts, next, .. } = self;
        let mut overlay_parse = OverlayParse {
            parser,
            rope,
            grammar,
            old: parts.drain(..).peekable(),
            next,
            ranges,
        };
        nodes(&mut overlay_parse)?;
        drop(overlay_parse);
        mem::swap(parts, next);
        next.clear();
        self.is_stale = false;
        self.check_invariants();
        Ok(())
    }

    /// The bytes each tree was parsed over, which tests compare with a syntax made from the text.
    #[cfg(test)]
    pub(super) fn ranges(&self) -> Vec<Vec<(usize, usize)>> {
        self.parts
            .iter()
            .map(|part| {
                part.tree
                    .included_ranges()
                    .iter()
                    .map(|range| (range.start_byte, range.end_byte))
                    .collect()
            })
            .collect()
    }

    /// Checks the rules every function has to leave the trees in. Debug builds only.
    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        assert!(
            self.parts.iter().all(|part| part.start <= part.end)
                && self
                    .parts
                    .windows(2)
                    .all(|pair| pair[0].end <= pair[1].start),
            "parse makes a tree for each node, they come in order and don't overlap, and edit moves \
             the parts the way the text moves"
        );
        assert!(
            self.is_stale
                || self
                    .parts
                    .iter()
                    .all(|part| !part.is_stale && part.start < part.end),
            "parse brings every part up to date and only makes them for nodes with text in them, \
             and edit marks the trees as stale when it marks a part"
        );
    }
}

impl Clone for Trees {
    /// The scratch space isn't copied.
    fn clone(&self) -> Self {
        Self {
            parts: self.parts.clone(),
            next: vec![],
            is_stale: self.is_stale,
        }
    }
}

/// The trees of an overlay: a grammar that parses every node of the layer below of some kinds.
#[derive(Clone)]
pub(super) struct OverlayLayer {
    grammar: Arc<Grammar>,
    trees: Trees,
}

impl OverlayLayer {
    pub(super) fn new(grammar: Arc<Grammar>) -> Self {
        Self {
            grammar,
            trees: Trees::new(),
        }
    }

    pub(super) fn grammar(&self) -> &Arc<Grammar> {
        &self.grammar
    }

    pub(super) fn trees(&self) -> &Trees {
        &self.trees
    }

    pub(super) fn trees_mut(&mut self) -> &mut Trees {
        &mut self.trees
    }

    /// Parses the nodes of `root` of one of the `kinds`, as `Trees::parse` says.
    pub(super) fn parse(
        &mut self,
        parser: &mut Parser,
        rope: &Rope,
        root: &Tree,
        kinds: &[u16],
        ranges: &mut Vec<Range>,
    ) -> Result<()> {
        if !self.trees.is_stale() {
            return Ok(());
        }
        self.trees
            .parse(parser, rope, &self.grammar, ranges, |overlay_parse| {
                add_nodes(overlay_parse, root, kinds)
            })
    }
}

/// Adds a part for every node of `root` of one of the `kinds`.
fn add_nodes(overlay_parse: &mut OverlayParse<'_>, root: &Tree, kinds: &[u16]) -> Result<()> {
    visit(root, kinds, |node| {
        overlay_parse.add_part(node.start_byte(), node.end_byte(), |ranges| {
            ranges_without_children(node, ranges);
        })
    })
}

/// What a parse of trees carries from one node to the next.
pub(super) struct OverlayParse<'a> {
    parser: &'a mut Parser,
    rope: &'a Rope,
    grammar: &'a Grammar,
    /// The parts from before, which a node takes the one that is its own from.
    old: Peekable<Drain<'a, Part>>,
    /// The parts of the nodes so far.
    next: &'a mut Vec<Part>,
    ranges: &'a mut Vec<Range>,
}

impl OverlayParse<'_> {
    /// Gives the node that starts at `start` and ends at `end` a part: the old one for it if no
    /// edit touched it and it is over the same stretches, else a new tree. A node with no text of
    /// its own gets none.
    ///
    /// `fill_ranges` puts the ranges of the node into the buffer it is given. It runs for every
    /// node, since an edit outside a node can change which of its bytes are its own: whether the
    /// `>` that starts a line is a mark of a quote depends on the lines above.
    pub(super) fn add_part(
        &mut self,
        start: usize,
        end: usize,
        fill_ranges: impl FnOnce(&mut Vec<Range>),
    ) -> Result<()> {
        // Parts that end before the node are of nodes that are gone
        while self.old.next_if(|part| part.end < start).is_some() {}
        let old = self.old.next_if(|part| part.start == start);
        fill_ranges(self.ranges);
        if self.ranges.is_empty() {
            return Ok(());
        }
        let relative = self
            .ranges
            .iter()
            .map(|range| range.start_byte - start..range.end_byte - start);
        let kept = old.filter(|part| {
            !part.is_stale && part.end == end && relative.clone().eq(part.ranges.iter().cloned())
        });
        if let Some(part) = kept {
            self.next.push(part);
            return Ok(());
        }
        let relative = relative.collect();
        self.parser.set_included_ranges(self.ranges)?;
        let rope = self.rope;
        // From nothing, and not from the tree the node had: a grammar that is parsed from an old
        // tree can give another tree than from nothing for the same text, and the fuzz test found
        // that the inline grammar of Markdown does. A node is a paragraph, so parsing it again is
        // cheap.
        let tree = self
            .parser
            .parse_with_options(&mut |byte, _| rope::text_from(rope, byte), None, None)
            .ok_or_else(|| Error::ParseStopped(self.grammar.tag.clone()))?;
        self.next.push(Part {
            tree,
            start,
            end,
            ranges: relative,
            is_stale: false,
        });
        Ok(())
    }
}

/// Where the byte `byte` of the text from before `edit` is after it.
fn moved(byte: usize, edit: &InputEdit) -> usize {
    if byte >= edit.old_end_byte {
        byte - edit.old_end_byte + edit.new_end_byte
    } else if byte > edit.start_byte {
        edit.new_end_byte
    } else {
        byte
    }
}

/// Calls `each` with every node of `tree` whose kind is one of `kinds`, in the order they come.
/// A node that matches is not searched inside, so a match in a match is one node. Stops at the
/// first error.
pub(super) fn visit<'tree>(
    tree: &'tree Tree,
    kinds: &[u16],
    mut each: impl FnMut(Node<'tree>) -> Result<()>,
) -> Result<()> {
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        if kinds.contains(&node.kind_id()) {
            each(node)?;
        } else if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return Ok(());
            }
        }
    }
}

/// Replaces the contents of `out` with the stretches of `node` that none of its named children
/// cover. A stretch with no text in it is left out.
///
/// Only the named children are cut out. They are the syntax of the layer below that sits inside
/// the node and isn't the overlay's text, such as the `>` that starts every line of a quote. The
/// children with no name are tokens of the node, and the overlay needs them: the `*` of an
/// emphasis is one.
pub(super) fn ranges_without_children(node: Node<'_>, out: &mut Vec<Range>) {
    out.clear();
    let mut start_byte = node.start_byte();
    let mut start_point = node.start_position();
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.start_byte() > start_byte {
            out.push(Range {
                start_byte,
                end_byte: child.start_byte(),
                start_point,
                end_point: child.start_position(),
            });
        }
        start_byte = child.end_byte();
        start_point = child.end_position();
    }
    if node.end_byte() > start_byte {
        out.push(Range {
            start_byte,
            end_byte: node.end_byte(),
            start_point,
            end_point: node.end_position(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{Syntax, tests};

    /// The byte ranges of every node of `kind` in the Rust text `text`, without the named
    /// children, a list for each node.
    fn found(text: &str, kind: &str) -> Vec<Vec<(usize, usize)>> {
        let (mut loader, grammar) = tests::rust();
        let kinds = [grammar.language.id_for_node_kind(kind, true)];
        let mut syntax = Syntax::new(grammar);
        loader.parse(&Rope::from(text), &mut syntax).unwrap();
        let tree = syntax.root().tree().unwrap();
        let mut found = vec![];
        let mut ranges = vec![];

        visit(tree, &kinds, |node| {
            ranges_without_children(node, &mut ranges);
            found.push(
                ranges
                    .iter()
                    .map(|range| (range.start_byte, range.end_byte))
                    .collect(),
            );
            Ok(())
        })
        .unwrap();

        found
    }

    #[test]
    fn a_node_without_its_named_children_is_the_text_between_them() {
        assert_eq!(
            found("fn a() {}", "function_item"),
            [[(0, 3), (6, 7)]],
            "`fn ` and the space after the parameters, as `fn` is no named child"
        );
    }

    #[test]
    fn a_match_inside_a_match_is_not_searched() {
        assert_eq!(
            found("fn a() { fn b() {} }", "function_item"),
            [[(0, 3), (6, 7)]],
            "the inner function is part of the body, which is a child of the outer one"
        );
    }

    #[test]
    fn every_match_is_found_in_the_order_it_comes() {
        assert_eq!(
            found("fn a() {}\nfn b() {}", "function_item"),
            [[(0, 3), (6, 7)], [(10, 13), (16, 17)]],
            "a list for each node"
        );
    }

    #[test]
    fn a_kind_that_is_not_in_the_text_finds_nothing() {
        assert_eq!(
            found("fn a() {}", "struct_item").len(),
            0,
            "no node of that kind, no range"
        );
    }

    #[test]
    fn a_node_moves_with_an_edit_that_comes_before_or_inside_it() {
        let edit = |start_byte, old_end_byte, new_end_byte| InputEdit {
            start_byte,
            old_end_byte,
            new_end_byte,
            start_position: tree_sitter::Point::new(0, start_byte),
            old_end_position: tree_sitter::Point::new(0, old_end_byte),
            new_end_position: tree_sitter::Point::new(0, new_end_byte),
        };

        assert_eq!(
            moved(10, &edit(2, 4, 7)),
            13,
            "after: by what the edit added"
        );
        assert_eq!(moved(1, &edit(2, 4, 7)), 1, "before: where it was");
        assert_eq!(
            moved(3, &edit(2, 4, 7)),
            7,
            "inside: the end of the new text"
        );
        assert_eq!(
            moved(4, &edit(2, 4, 7)),
            7,
            "at the end of what was replaced"
        );
    }
}
