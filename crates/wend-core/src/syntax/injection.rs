use std::{cmp, ops, sync::Arc};

use crop::Rope;
use tree_sitter::{
    InputEdit, Node, Parser, Query, QueryCursor, QueryMatch, Range, StreamingIterator, Tree,
};

use super::{
    Grammar, Injections, Result,
    overlay::{self, OverlayParse, Trees},
    rope,
};

/// The layers of the text that another language is written in, which the injections query of the
/// grammar finds: a layer for each language name that the text uses, such as the `rust` of a
/// fenced block in Markdown.
///
/// The text names a language, and what the language is, is for the editor to say: a layer waits
/// until it is told which grammar the name means, or that there is none. A layer with no grammar
/// has no trees.
///
/// After every call a layer has trees only if it has a grammar, and its trees keep their own
/// rules, and after a parse there is a layer for each name the text uses and for no other.
/// `check_invariants` checks the first two.
pub(super) struct InjectedLayers {
    layers: Vec<Injected>,
    /// Set when the nodes the query finds may not be the ones there were, or a layer got its
    /// grammar, so the query has to run again.
    needs_scan: bool,
    /// What the last scan found, kept between parses so that a parse doesn't allocate.
    found: Vec<Found>,
    flat: Vec<Range>,
    name: String,
}

#[derive(Clone)]
struct Injected {
    name: Box<str>,
    status: Status,
    trees: Trees,
    /// Set when the last scan found the name in the text, so a layer for a name that was typed
    /// on the way to another, such as `r` and `ru` on the way to `rust`, is dropped.
    is_used: bool,
}

#[derive(Clone)]
enum Status {
    /// The editor hasn't said what the name means yet.
    Waiting,
    /// No language has the name, so the text stays as it is.
    Unknown,
    Ready(Arc<Grammar>),
}

/// A node that the query says is written in the language of the layer `layer`.
struct Found {
    layer: usize,
    start: usize,
    end: usize,
    /// Where the ranges of the node are in `InjectedLayers::flat`.
    ranges: ops::Range<usize>,
}

impl InjectedLayers {
    pub(super) fn new() -> Self {
        Self {
            layers: vec![],
            needs_scan: true,
            found: vec![],
            flat: vec![],
            name: String::new(),
        }
    }

    /// Whether the trees of the layers are behind the text, or the languages it names.
    pub(super) fn needs_scan(&self) -> bool {
        self.needs_scan
    }

    /// The names of the languages that the text uses and the editor hasn't said anything about.
    pub(super) fn waiting(&self) -> impl Iterator<Item = &str> {
        self.layers
            .iter()
            .filter(|layer| matches!(layer.status, Status::Waiting))
            .map(|layer| &*layer.name)
    }

    /// Says what the language `name` is: the grammar it is written with, or none when no
    /// language has the name. Does nothing for a name the text doesn't use.
    pub(super) fn resolve(&mut self, name: &str, grammar: Option<&Arc<Grammar>>) {
        let Some(layer) = self.layers.iter_mut().find(|layer| &*layer.name == name) else {
            return;
        };
        if let Some(grammar) = grammar {
            layer.status = Status::Ready(Arc::clone(grammar));
        } else {
            layer.status = Status::Unknown;
            layer.trees.clear();
        }
        self.needs_scan = true;
    }

    /// The grammars of the layers that have one, with their trees.
    pub(super) fn ready(&self) -> impl Iterator<Item = (&Arc<Grammar>, &Trees)> {
        self.layers.iter().filter_map(|layer| match &layer.status {
            Status::Ready(grammar) => Some((grammar, &layer.trees)),
            Status::Waiting | Status::Unknown => None,
        })
    }

    /// Moves the trees along with an edit.
    pub(super) fn edit(&mut self, edit: &InputEdit) {
        for layer in &mut self.layers {
            layer.trees.edit(edit);
        }
        self.needs_scan = true;
    }

    /// Throws the trees away, for text that was replaced as a whole and has no edit to follow.
    pub(super) fn reset(&mut self) {
        for layer in &mut self.layers {
            layer.trees.reset();
        }
        self.needs_scan = true;
    }

    /// Finds the nodes of `root` that the query says another language is written in, and parses
    /// them where the language has a grammar.
    pub(super) fn parse(
        &mut self,
        parser: &mut Parser,
        rope: &Rope,
        root: &Tree,
        injections: &Injections,
        cursor: &mut QueryCursor,
        ranges: &mut Vec<Range>,
    ) -> Result<()> {
        if !self.needs_scan {
            return Ok(());
        }
        self.scan(root, injections, cursor, rope, ranges);
        let Self {
            layers,
            found,
            flat,
            ..
        } = self;
        for (index, layer) in layers.iter_mut().enumerate() {
            let Status::Ready(grammar) = &layer.status else {
                layer.trees.clear();
                continue;
            };
            let mine = found.iter().filter(|node| node.layer == index);
            layer
                .trees
                .parse(parser, rope, grammar, ranges, |overlay_parse| {
                    add_found(overlay_parse, mine, flat)
                })?;
        }
        layers.retain(|layer| layer.is_used);
        self.needs_scan = false;
        self.check_invariants();
        Ok(())
    }

    /// Runs the query over the whole tree and keeps what it finds: for each node, the layer of
    /// its language, which is made for a name the text uses for the first time, and its ranges,
    /// worked out only for a language that has a grammar. The nodes of a layer are in the order of
    /// the text and don't overlap.
    fn scan(
        &mut self,
        root: &Tree,
        injections: &Injections,
        cursor: &mut QueryCursor,
        rope: &Rope,
        ranges: &mut Vec<Range>,
    ) {
        let Self {
            layers,
            found,
            flat,
            name,
            ..
        } = self;
        found.clear();
        flat.clear();
        for layer in layers.iter_mut() {
            layer.is_used = false;
        }
        // A highlight may have narrowed it to what is on the screen
        cursor.set_byte_range(0..usize::MAX);
        let text = |node: Node<'_>| {
            rope::slice(rope, node.byte_range())
                .chunks()
                .map(str::as_bytes)
        };
        let mut matches = cursor.matches(&injections.query, root.root_node(), text);
        while let Some(found_match) = matches.next() {
            let Some(content) = found_match
                .nodes_for_capture_index(injections.content)
                .next()
            else {
                continue;
            };
            language_name(found_match, injections, rope, name);
            if name.is_empty() {
                continue;
            }
            let index = layer_of(layers, name);
            layers[index].is_used = true;
            if !matches!(layers[index].status, Status::Ready(_)) {
                continue;
            }
            overlay::ranges_without_children(content, ranges);
            if ranges.is_empty() {
                continue;
            }
            let from = flat.len();
            flat.extend_from_slice(ranges);
            found.push(Found {
                layer: index,
                start: content.start_byte(),
                end: content.end_byte(),
                ranges: from..flat.len(),
            });
        }
        found.sort_unstable_by_key(|node| (node.layer, node.start, cmp::Reverse(node.end)));
        // Two nodes of one language that overlap are one text to it, so the second is left out
        found.dedup_by(|current, previous| {
            current.layer == previous.layer && current.start < previous.end
        });
    }

    /// Checks the rules every function has to leave the layers in. Debug builds only.
    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        for layer in &self.layers {
            layer.trees.check_invariants();
        }
        assert!(
            self.layers.iter().all(|layer| {
                matches!(layer.status, Status::Ready(_)) || layer.trees.is_empty()
            }),
            "a layer has trees only for a grammar, since parse clears the trees of one that has none"
        );
        let mut names: Vec<&str> = self.layers.iter().map(|layer| &*layer.name).collect();
        names.sort_unstable();
        assert!(
            names.windows(2).all(|pair| pair[0] != pair[1]),
            "a layer is made once for each name the text uses"
        );
    }
}

impl Clone for InjectedLayers {
    /// The scratch space isn't copied.
    fn clone(&self) -> Self {
        Self {
            layers: self.layers.clone(),
            needs_scan: self.needs_scan,
            found: vec![],
            flat: vec![],
            name: String::new(),
        }
    }
}

/// Adds a part for each of the nodes the scan found.
fn add_found<'a>(
    overlay_parse: &mut OverlayParse<'_>,
    nodes: impl Iterator<Item = &'a Found>,
    flat: &[Range],
) -> Result<()> {
    for node in nodes {
        overlay_parse.add_part(node.start, node.end, |ranges| {
            ranges.clear();
            ranges.extend_from_slice(&flat[node.ranges.clone()]);
        })?;
    }
    Ok(())
}

/// Replaces the contents of `name` with the language that `found` says its content is written
/// in: the one the pattern fixes, else the text of the node the query captured for it. It is
/// empty for a match that names none.
fn language_name(
    found: &QueryMatch<'_, '_>,
    injections: &Injections,
    rope: &Rope,
    name: &mut String,
) {
    name.clear();
    if let Some(fixed) = fixed_language(&injections.query, found.pattern_index) {
        name.push_str(fixed);
        return;
    }
    let named = injections
        .language
        .and_then(|capture| found.nodes_for_capture_index(capture).next());
    if let Some(node) = named {
        for chunk in rope::slice(rope, node.byte_range()).chunks() {
            name.push_str(chunk);
        }
    }
}

/// The language a pattern of the query says for every node it finds, with `#set!
/// injection.language "name"`, none for a pattern that takes it from the text.
pub(super) fn fixed_language(query: &Query, pattern: usize) -> Option<&str> {
    query
        .property_settings(pattern)
        .iter()
        .find(|property| &*property.key == "injection.language")
        .and_then(|property| property.value.as_deref())
}

/// The position of the layer called `name`, which is made when the text uses the name for the
/// first time.
fn layer_of(layers: &mut Vec<Injected>, name: &str) -> usize {
    if let Some(index) = layers.iter().position(|layer| &*layer.name == name) {
        return index;
    }
    layers.push(Injected {
        name: name.into(),
        status: Status::Waiting,
        trees: Trees::new(),
        is_used: true,
    });
    layers.len() - 1
}
