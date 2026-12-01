use std::{fmt, mem, ops::Range, sync::Arc};

use crop::Rope;
use tree_sitter::{
    Language, Node, Parser, Query, QueryCursor, QueryMatch, StreamingIterator, Tree,
};

use crate::number;

mod error;
pub use error::{Error, Result};
mod exports;
mod highlight;
pub use highlight::Highlight;
mod layer;
use layer::Layer;
mod loader;
pub use loader::{Loader, OverlaySource};
mod overlay;
use overlay::OverlayLayer;
mod rope;

/// Names a language, like `rust`. It is what a buffer is tagged with and what the frontend is
/// asked to provide the grammar for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LanguageTag(Arc<str>);

impl LanguageTag {
    #[must_use]
    pub fn new(tag: &str) -> Self {
        Self(tag.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A language's parser and highlights query, loaded once by the `Loader` and shared by every
/// buffer written in it, with the grammars that overlay it.
pub struct Grammar {
    tag: LanguageTag,
    language: Language,
    query: Query,
    /// What each of the query's captures highlights as, by capture index.
    captures: Box<[Option<Highlight>]>,
    /// The grammars that parse parts of the text of this one, in the order their highlights go
    /// over it. They are loaded with it and belong to it, so a grammar of the same name that
    /// another language loads is a different value.
    overlays: Box<[Overlay]>,
}

impl Grammar {
    #[must_use]
    pub fn tag(&self) -> &LanguageTag {
        &self.tag
    }
}

/// A grammar that parses parts of the text of the language it overlays: every node of that
/// language's own tree of one of the `kinds`, each as a text of its own and without its named
/// children.
struct Overlay {
    grammar: Arc<Grammar>,
    /// The ids of the kinds in the root grammar, which `Loader::load` checked are named nodes
    /// of it.
    kinds: Box<[u16]>,
}

/// A stretch of text and what it is.
type Span = (Range<usize>, Highlight);

/// What a buffer knows about its text as code: the grammar it's written in, and the trees of
/// its last parse.
///
/// There is a layer for the grammar and one for each of its overlays. The grammar's own layer is
/// one tree over the whole text. An overlay has a tree for each node of that tree that it
/// parses, so it is parsed after it.
///
/// An edit moves every tree along and marks the ones it touches stale, `Loader::parse` brings
/// them up to date. Highlighting works from whatever trees there are, so it never waits for a
/// parse.
///
/// After every call there is an overlay layer for each overlay of the grammar, in the same order,
/// and a root layer that isn't stale has a tree. `check_invariants` checks them.
pub(crate) struct Syntax {
    root: Layer,
    overlays: Box<[OverlayLayer]>,
    cursor: QueryCursor,
    /// The ranges of the node an overlay parses, kept between parses so one doesn't allocate.
    ranges: Vec<tree_sitter::Range>,
    /// The stretches `highlights` gives, the ones of the layer it is on and the ones of the
    /// layers under it, kept between frames so that a frame doesn't allocate.
    spans: Vec<Span>,
    layer_spans: Vec<Span>,
    merged: Vec<Span>,
}

impl Syntax {
    #[must_use]
    pub(crate) fn new(grammar: Arc<Grammar>) -> Self {
        let overlays = grammar
            .overlays
            .iter()
            .map(|overlay| OverlayLayer::new(Arc::clone(&overlay.grammar)))
            .collect();
        Self {
            root: Layer::new(grammar),
            overlays,
            cursor: QueryCursor::new(),
            ranges: vec![],
            spans: vec![],
            layer_spans: vec![],
            merged: vec![],
        }
    }

    #[cfg(test)]
    fn root(&self) -> &Layer {
        &self.root
    }

    /// Returns the language of the grammar this syntax parses with.
    #[must_use]
    pub(crate) fn tag(&self) -> &LanguageTag {
        self.root.grammar().tag()
    }

    /// Returns whether this is the syntax of `grammar` itself, and not of an older load of
    /// the same language.
    #[must_use]
    pub(crate) fn is_of(&self, grammar: &Arc<Grammar>) -> bool {
        Arc::ptr_eq(self.root.grammar(), grammar)
    }

    /// Moves the trees along with replacing `range` of `rope` with `text`. Takes the rope
    /// from before the replace, where the old end of the range still exists.
    pub(crate) fn edit(&mut self, rope: &Rope, range: &Range<usize>, text: &str) {
        let edit = rope::input_edit(rope, range, text);
        self.root.edit(&edit);
        for overlay in &mut self.overlays {
            overlay.edit(&edit);
        }
        self.check_invariants();
    }

    /// Throws the trees away, for text that was replaced as a whole and has no edit to follow.
    pub(crate) fn reset(&mut self) {
        self.root.reset();
        for overlay in &mut self.overlays {
            overlay.reset();
        }
        self.check_invariants();
    }

    /// Checks the rules every function has to leave the syntax in. Debug builds only.
    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        assert_eq!(
            self.overlays.len(),
            self.root.grammar().overlays.len(),
            "new makes a layer for each of the overlays of the grammar"
        );
        assert!(
            self.root.is_stale() || self.root.tree().is_some(),
            "a layer is only up to date after a parse made a tree, and edit and reset mark it stale"
        );
        for overlay in &self.overlays {
            overlay.check_invariants();
        }
    }

    /// Parses `rope` where a tree is stale: the grammar's own layer first, then each overlay
    /// over the nodes of the new tree that it parses.
    fn parse(&mut self, parser: &mut Parser, rope: &Rope) -> Result<()> {
        let Self {
            root,
            overlays,
            ranges,
            ..
        } = self;
        root.parse(parser, rope)?;
        let tree = root.tree().expect("a layer that was parsed has a tree");
        for (layer, overlay) in overlays.iter_mut().zip(&root.grammar().overlays) {
            layer.parse(parser, rope, tree, &overlay.kinds, ranges)?;
        }
        self.check_invariants();
        Ok(())
    }

    /// The highlighted stretches of `rope` that touch `bytes`, in the order they start. Nothing
    /// is highlighted until the first parse.
    ///
    /// Stretches nest and overlap, an escape inside a string for one, and the one that
    /// comes later is the more specific. The first ones can start before `bytes`. Where an
    /// overlay and the grammar it overlays start at the same byte, the overlay comes later, so
    /// it wins.
    pub(crate) fn highlights<'a>(
        &'a mut self,
        rope: &'a Rope,
        bytes: Range<usize>,
    ) -> impl Iterator<Item = Span> + 'a {
        let Self {
            root,
            overlays,
            cursor,
            spans,
            layer_spans,
            merged,
            ..
        } = self;
        cursor.set_byte_range(bytes.clone());
        spans.clear();
        if let Some(tree) = root.tree() {
            extend_highlights(root.grammar(), tree, cursor, rope, spans);
        }
        for layer in overlays.iter() {
            layer_spans.clear();
            for tree in layer.trees_touching(&bytes) {
                extend_highlights(layer.grammar(), tree, cursor, rope, layer_spans);
            }
            if layer_spans.is_empty() {
                continue;
            }
            merge(spans, layer_spans, merged);
            mem::swap(spans, merged);
        }
        let spans: &'a [Span] = spans;
        spans.iter().cloned()
    }
}

/// Adds to `out` the stretches of `tree` that `grammar`'s query highlights and that `cursor` is
/// set to, in the order they start. Captures without a highlight, like the ones a query only
/// uses in predicates, are skipped.
fn extend_highlights(
    grammar: &Grammar,
    tree: &Tree,
    cursor: &mut QueryCursor,
    rope: &Rope,
    out: &mut Vec<Span>,
) {
    let text = |node: Node<'_>| {
        rope.byte_slice(node.byte_range())
            .chunks()
            .map(str::as_bytes)
    };
    let mut captures = cursor.captures(&grammar.query, tree.root_node(), text);
    while let Some((query_match, index)) = captures.next() {
        out.extend(capture_highlight(grammar, query_match, *index));
    }
}

/// Replaces the contents of `out` with the stretches of `base` and of `over`, both in the order
/// they start, in that order. A stretch of `over` comes after one of `base` that starts at the
/// same byte.
fn merge(base: &[Span], over: &[Span], out: &mut Vec<Span>) {
    out.clear();
    let (mut base_next, mut over_next) = (0, 0);
    while let (Some(low), Some(high)) = (base.get(base_next), over.get(over_next)) {
        if high.0.start < low.0.start {
            out.push(high.clone());
            over_next += 1;
        } else {
            out.push(low.clone());
            base_next += 1;
        }
    }
    out.extend_from_slice(&base[base_next..]);
    out.extend_from_slice(&over[over_next..]);
}

impl Clone for Syntax {
    /// The cursor and the buffers are scratch space, so the clone gets new ones.
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            overlays: self.overlays.clone(),
            cursor: QueryCursor::new(),
            ranges: vec![],
            spans: vec![],
            layer_spans: vec![],
            merged: vec![],
        }
    }
}

impl fmt::Debug for Syntax {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Syntax")
            .field("language", self.tag())
            .field("overlays", &self.overlays.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Grammar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Grammar")
            .field("tag", &self.tag)
            .finish_non_exhaustive()
    }
}

/// The stretch of text and highlight of capture `index` of `query_match`, none for a capture
/// without a highlight.
fn capture_highlight(
    grammar: &Grammar,
    query_match: &QueryMatch<'_, '_>,
    index: usize,
) -> Option<Span> {
    let capture = query_match.captures()[index];
    let highlight = grammar.captures[number::exact::<u32, usize>(capture.index)]?;
    Some((capture.node.byte_range(), highlight))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{cell::RefCell, sync::Arc};

    use super::*;
    use crate::{buffer::Buffer, test_grammar};

    /// A loader that has the Rust grammar, and that grammar.
    pub(crate) fn rust() -> (Loader, Arc<Grammar>) {
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let mut loader = Loader::new().unwrap();
        let grammar = loader
            .load(LanguageTag::new("rust"), &wasm, &highlights, &[])
            .unwrap();
        (loader, grammar)
    }

    /// A buffer of Rust code, parsed.
    pub(crate) fn rust_buffer(text: &str) -> (Loader, Buffer) {
        let (mut loader, grammar) = rust();
        let mut buffer = Buffer::from(text);
        buffer.set_language(Some(LanguageTag::new("rust")));
        buffer.attach(&grammar);
        buffer.reparse(&mut loader).unwrap();
        (loader, buffer)
    }

    #[test]
    fn highlights_name_the_text_they_cover() {
        let text = "fn main() { let s = \"hi\"; }";
        let (_, mut buffer) = rust_buffer(text);

        let found: Vec<_> = buffer
            .highlights(0..text.len())
            .map(|(bytes, highlight)| (&text[bytes], highlight))
            .collect();

        assert!(found.contains(&("fn", Highlight::Keyword)), "{found:?}");
        assert!(found.contains(&("main", Highlight::Function)), "{found:?}");
        assert!(found.contains(&("\"hi\"", Highlight::String)), "{found:?}");
    }

    #[test]
    fn highlights_only_touch_the_range() {
        let text = "fn a() {}\nfn b() {}\n";
        let (_, mut buffer) = rust_buffer(text);

        let names: Vec<_> = buffer
            .highlights(10..text.len())
            .map(|(bytes, _)| &text[bytes])
            .collect();

        assert!(names.contains(&"b"), "{names:?}");
        assert!(!names.contains(&"a"), "{names:?}");
    }

    #[test]
    fn an_edit_is_followed_once_the_buffer_is_parsed_again() {
        let (mut loader, mut buffer) = rust_buffer("fn a() {}");

        buffer.edit(3..4, "bb");
        buffer.reparse(&mut loader).unwrap();

        let text = buffer.rope().to_string();
        let names: Vec<_> = buffer
            .highlights(0..text.len())
            .map(|(bytes, highlight)| (&text[bytes], highlight))
            .collect();
        assert!(
            names.contains(&("bb", Highlight::Function)),
            "the renamed function is highlighted whole, got {names:?}"
        );
    }

    #[test]
    fn a_buffer_with_no_parse_has_no_highlights() {
        let (_, grammar) = rust();
        let mut buffer = Buffer::from("fn a() {}");
        buffer.set_language(Some(LanguageTag::new("rust")));
        buffer.attach(&grammar);

        assert_eq!(
            buffer.highlights(0..9).count(),
            0,
            "the tree comes from the first parse"
        );
    }

    /// A loader and the Rust grammar, overlaid by Rust itself over what is inside a string, so
    /// that the text of a string is highlighted as code as well.
    pub(crate) fn rust_in_strings() -> (Loader, Arc<Grammar>) {
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let mut loader = Loader::new().unwrap();
        let on = [Box::from("string_content")];
        let overlays = [OverlaySource {
            tag: LanguageTag::new("rust_in_strings"),
            wasm: &wasm,
            highlights: &highlights,
            on: &on,
        }];
        let grammar = loader
            .load(LanguageTag::new("rust"), &wasm, &highlights, &overlays)
            .unwrap();
        (loader, grammar)
    }

    thread_local! {
        static RUST_IN_STRINGS: (RefCell<Loader>, Arc<Grammar>) = {
            let (loader, grammar) = rust_in_strings();
            (RefCell::new(loader), grammar)
        };
    }

    /// Runs `test` with the grammar of `rust_in_strings` and its loader, which each thread builds
    /// once, as loading two grammars takes far longer than a test case.
    pub(crate) fn with_rust_in_strings<R>(test: impl FnOnce(&mut Loader, &Arc<Grammar>) -> R) -> R {
        RUST_IN_STRINGS.with(|(loader, grammar)| test(&mut loader.borrow_mut(), grammar))
    }

    /// A buffer of Rust code with the overlay of `rust_in_strings`, parsed.
    fn overlaid_buffer(loader: &mut Loader, grammar: &Arc<Grammar>, text: &str) -> Buffer {
        let mut buffer = Buffer::from(text);
        buffer.set_language(Some(LanguageTag::new("rust")));
        buffer.attach(grammar);
        buffer.reparse(loader).unwrap();
        buffer
    }

    /// The highlights of the whole text, with the text each one covers.
    fn highlighted(buffer: &mut Buffer, text: &str) -> Vec<(Range<usize>, Highlight)> {
        buffer.highlights(0..text.len()).collect()
    }

    /// Where the last highlight of `highlight` over the text `wanted` is among `found`.
    fn last_position(
        found: &[(Range<usize>, Highlight)],
        text: &str,
        wanted: &str,
        highlight: Highlight,
    ) -> Option<usize> {
        found
            .iter()
            .rposition(|(bytes, kind)| &text[bytes.clone()] == wanted && *kind == highlight)
    }

    #[test]
    fn an_overlay_highlights_the_parts_of_the_text_it_covers() {
        let text = "fn a() { let s = \"fn b() {}\"; }";
        with_rust_in_strings(|loader, grammar| {
            let mut buffer = overlaid_buffer(loader, grammar, text);

            let found = highlighted(&mut buffer, text);

            let keywords = found
                .iter()
                .filter(|(bytes, highlight)| {
                    &text[bytes.clone()] == "fn" && *highlight == Highlight::Keyword
                })
                .count();
            assert_eq!(
                keywords, 2,
                "the fn of the function and the fn in the string"
            );
        });
    }

    #[test]
    fn the_overlay_comes_after_what_it_goes_over() {
        let text = "fn a() { let s = \"fn b() {}\"; }";
        with_rust_in_strings(|loader, grammar| {
            let mut buffer = overlaid_buffer(loader, grammar, text);

            let found = highlighted(&mut buffer, text);

            assert!(
                found
                    .windows(2)
                    .all(|pair| pair[0].0.start <= pair[1].0.start),
                "the highlights are in the order they start, whatever layer they are from"
            );
            let position =
                |wanted: &str, highlight: Highlight| last_position(&found, text, wanted, highlight);
            assert!(
                position("\"fn b() {}\"", Highlight::String) < position("fn", Highlight::Keyword),
                "the string is first and the keyword in it is later, so it wins"
            );
        });
    }

    #[test]
    fn text_with_nothing_to_overlay_is_highlighted_as_without_an_overlay() {
        let text = "fn a() { let n = 1; }";
        with_rust_in_strings(|loader, grammar| {
            let mut overlaid = overlaid_buffer(loader, grammar, text);
            let (_, mut plain) = rust_buffer(text);

            assert_eq!(
                highlighted(&mut overlaid, text),
                highlighted(&mut plain, text),
                "no string, no overlay layer"
            );
        });
    }

    #[test]
    fn editing_in_steps_highlights_as_parsing_the_result_does() {
        with_rust_in_strings(|loader, grammar| {
            let mut text = String::from("fn a() {}");
            let mut buffer = overlaid_buffer(loader, grammar, &text);
            // What to find in the text, and what to put over it
            let steps = [
                ("}", " let s = \"x\"; }"),
                ("x", "fn c() {}"),
                ("c()", "d(e: u8)"),
                ("let s = \"fn d(e: u8) {}\";", "let n = 1;"),
                (
                    "let n = 1;",
                    "let t = \"fn f() {}\"; let u = \"let g = 2;\";",
                ),
                ("fn f", "fn "),
                ("; let u", ";\n let u"),
            ];
            for (find, replacement) in steps {
                let start = text.find(find).expect("every step finds its text");
                let range = start..start + find.len();
                buffer.edit(range.clone(), replacement);
                text.replace_range(range, replacement);
                buffer.reparse(loader).unwrap();

                let mut fresh = overlaid_buffer(loader, grammar, &text);
                assert_eq!(
                    highlighted(&mut buffer, &text),
                    highlighted(&mut fresh, &text),
                    "after replacing {find:?} with {replacement:?}, in {text:?}"
                );
            }
        });
    }

    #[test]
    fn a_new_text_has_its_overlay_parsed_again() {
        let text = "fn a() { let s = \"fn b() {}\"; }";
        with_rust_in_strings(|loader, grammar| {
            let mut buffer = overlaid_buffer(loader, grammar, text);

            buffer.update(b"fn a() {}").unwrap();
            buffer.reparse(loader).unwrap();

            let found = highlighted(&mut buffer, "fn a() {}");
            assert!(
                found.iter().all(|(bytes, _)| bytes.end <= 9),
                "nothing is left of the text that is gone, got {found:?}"
            );
        });
    }

    #[test]
    fn merging_keeps_both_in_the_order_they_start_and_the_later_layer_after() {
        let base = [(0..9, Highlight::String), (12..14, Highlight::Keyword)];
        let over = [(0..2, Highlight::Escape), (5..6, Highlight::Comment)];
        let mut merged = vec![(0..0, Highlight::Label)];

        merge(&base, &over, &mut merged);

        assert_eq!(
            merged,
            [
                (0..9, Highlight::String),
                (0..2, Highlight::Escape),
                (5..6, Highlight::Comment),
                (12..14, Highlight::Keyword),
            ],
            "what was in the buffer is gone, and at byte 0 the overlay is after the base"
        );
    }

    #[test]
    fn merging_with_nothing_gives_the_other_side() {
        let some = [(1..2, Highlight::String)];
        let mut merged = vec![];

        merge(&some, &[], &mut merged);
        assert_eq!(merged, some);

        merge(&[], &some, &mut merged);
        assert_eq!(merged, some);
    }
}
