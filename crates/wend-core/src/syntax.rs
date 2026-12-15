use std::{fmt, mem, ops::Range, sync::Arc};

use crop::Rope;
use tree_sitter::{
    Language, Node, Parser, Query, QueryCursor, QueryMatch, StreamingIterator, Tree,
};
use wend_term::number;

mod error;
pub use error::{Error, Result};
mod exports;
#[cfg(test)]
mod fuzz;
mod highlight;
pub use highlight::Highlight;
mod injection;
use injection::InjectedLayers;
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
    /// What its injections query asks for, none for a grammar with no injections.
    injections: Option<Injections>,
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

/// The injections query of a grammar: it finds the nodes of the text that another language is
/// written in, and what that language is called.
struct Injections {
    query: Query,
    /// The capture of the node to parse, which the query always has.
    content: u32,
    /// The capture of the node whose text names the language. A query that says the language with
    /// `#set! injection.language` has none.
    language: Option<u32>,
}

impl Injections {
    /// Turns off the patterns that say the text is written in a grammar that overlays this one,
    /// which parses it already. Such a name is no language the editor could settle, so a pattern
    /// of it only finds nodes for nothing, and a document has one for every paragraph.
    fn skip_overlays(&mut self, overlays: &[OverlaySource<'_>]) {
        for pattern in 0..self.query.pattern_count() {
            let fixed = injection::fixed_language(&self.query, pattern);
            if fixed.is_some_and(|name| overlays.iter().any(|source| source.tag.as_str() == name)) {
                self.query.disable_pattern(pattern);
            }
        }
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
    injected: InjectedLayers,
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
            injected: InjectedLayers::new(),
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

    /// The bytes every tree of the overlays and of the injected layers was parsed over.
    #[cfg(test)]
    fn ranges_of_trees(&self) -> Vec<Vec<Vec<(usize, usize)>>> {
        let mut injected: Vec<_> = self
            .injected
            .ready()
            .map(|(_, trees)| trees.ranges())
            .collect();
        // The layers come in the order the names were found, which depends on the edits before
        injected.sort();
        self.overlays
            .iter()
            .map(|overlay| overlay.trees().ranges())
            .chain(injected)
            .collect()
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
            overlay.trees_mut().edit(&edit);
        }
        self.injected.edit(&edit);
        self.check_invariants();
    }

    /// Throws the trees away, for text that was replaced as a whole and has no edit to follow.
    pub(crate) fn reset(&mut self) {
        self.root.reset();
        for overlay in &mut self.overlays {
            overlay.trees_mut().reset();
        }
        self.injected.reset();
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
            overlay.trees().check_invariants();
        }
        self.injected.check_invariants();
    }

    /// Parses `rope` where a tree is stale: the grammar's own layer first, then each overlay
    /// over the nodes of the new tree that it parses, then the layers of the languages the text
    /// names, over the nodes its injections query finds.
    fn parse(&mut self, parser: &mut Parser, rope: &Rope) -> Result<()> {
        let result = self.try_parse(parser, rope);
        self.check_invariants();
        result
    }

    fn try_parse(&mut self, parser: &mut Parser, rope: &Rope) -> Result<()> {
        let Self {
            root,
            overlays,
            injected,
            cursor,
            ranges,
            ..
        } = self;
        root.parse(parser, rope)?;
        let tree = root.tree().expect("a layer that was parsed has a tree");
        for (layer, overlay) in overlays.iter_mut().zip(&root.grammar().overlays) {
            layer.parse(parser, rope, tree, &overlay.kinds, ranges)?;
        }
        if let Some(injections) = &root.grammar().injections {
            injected.parse(parser, rope, tree, injections, cursor, ranges)?;
        }
        Ok(())
    }

    /// The names of the languages the text uses, such as the one of a fenced block, that nothing
    /// has said what they mean yet. The injections of the grammar find them when it parses.
    pub(crate) fn waiting_injections(&self) -> impl Iterator<Item = &str> {
        self.injected.waiting()
    }

    /// Says which grammar the language `name` that the text uses is written with, none when no
    /// language has that name. The text of it is parsed from the next parse on.
    pub(crate) fn resolve_injection(&mut self, name: &str, grammar: Option<&Arc<Grammar>>) {
        self.injected.resolve(name, grammar);
        self.check_invariants();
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
            injected,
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
            for tree in layer.trees().trees_touching(&bytes) {
                extend_highlights(layer.grammar(), tree, cursor, rope, layer_spans);
            }
            if layer_spans.is_empty() {
                continue;
            }
            merge(spans, layer_spans, merged);
            mem::swap(spans, merged);
        }
        for (grammar, trees) in injected.ready() {
            layer_spans.clear();
            for tree in trees.trees_touching(&bytes) {
                extend_highlights(grammar, tree, cursor, rope, layer_spans);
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
        rope::slice(rope, node.byte_range())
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
            injected: self.injected.clone(),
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
            .load(LanguageTag::new("rust"), &wasm, &highlights, b"", &[])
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
    /// that the text of a string is highlighted as code as well. Its injections say the same
    /// text is written in the language `inner`, which a test says is Rust.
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
        let injections =
            b"((string_content) @injection.content (#set! injection.language \"inner\"))";
        let grammar = loader
            .load(
                LanguageTag::new("rust"),
                &wasm,
                &highlights,
                injections,
                &overlays,
            )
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

    /// A loader and the Rust grammar with an injections query that says the text inside a string
    /// is written in the language `inner`.
    fn rust_with_injections() -> (Loader, Arc<Grammar>) {
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let injections =
            b"((string_content) @injection.content (#set! injection.language \"inner\"))";
        let mut loader = Loader::new().unwrap();
        let grammar = loader
            .load(
                LanguageTag::new("rust"),
                &wasm,
                &highlights,
                injections,
                &[],
            )
            .unwrap();
        (loader, grammar)
    }

    /// Parses `rope` and says that every language the text names, which is only `inner`, is the
    /// Rust grammar, as the editor does for a name it can resolve, until there is nothing left to
    /// say.
    fn settle(loader: &mut Loader, grammar: &Arc<Grammar>, rope: &Rope, syntax: &mut Syntax) {
        loader.parse(rope, syntax).unwrap();
        loop {
            let waiting: Vec<String> = syntax.waiting_injections().map(str::to_owned).collect();
            if waiting.is_empty() {
                return;
            }
            for name in waiting {
                syntax.resolve_injection(&name, Some(grammar));
            }
            loader.parse(rope, syntax).unwrap();
        }
    }

    /// The syntax of `rope` with the language `inner` meaning the Rust grammar.
    fn injected_syntax(loader: &mut Loader, grammar: &Arc<Grammar>, rope: &Rope) -> Syntax {
        let mut syntax = Syntax::new(Arc::clone(grammar));
        settle(loader, grammar, rope, &mut syntax);
        syntax
    }

    fn keywords(syntax: &mut Syntax, rope: &Rope, text: &str) -> usize {
        syntax
            .highlights(rope, 0..text.len())
            .filter(|(bytes, highlight)| {
                &text[bytes.clone()] == "fn" && *highlight == Highlight::Keyword
            })
            .count()
    }

    #[test]
    fn a_language_the_text_names_waits_until_the_editor_says_what_it_is() {
        let text = "fn a() { let s = \"fn b() {}\"; }";
        let rope = Rope::from(text);
        let (mut loader, grammar) = rust_with_injections();
        let mut syntax = Syntax::new(Arc::clone(&grammar));

        loader.parse(&rope, &mut syntax).unwrap();

        assert_eq!(syntax.waiting_injections().collect::<Vec<_>>(), ["inner"]);
        assert_eq!(
            keywords(&mut syntax, &rope, text),
            1,
            "only the code is colored"
        );

        syntax.resolve_injection("inner", Some(&grammar));
        loader.parse(&rope, &mut syntax).unwrap();

        assert_eq!(syntax.waiting_injections().count(), 0, "it was told");
        assert_eq!(
            keywords(&mut syntax, &rope, text),
            2,
            "the fn in the string too"
        );
    }

    #[test]
    fn a_name_that_no_language_has_leaves_the_text_as_it_is() {
        let text = "fn a() { let s = \"fn b() {}\"; }";
        let rope = Rope::from(text);
        let (mut loader, grammar) = rust_with_injections();
        let mut syntax = Syntax::new(Arc::clone(&grammar));
        loader.parse(&rope, &mut syntax).unwrap();

        syntax.resolve_injection("inner", None);
        loader.parse(&rope, &mut syntax).unwrap();

        assert_eq!(
            syntax.waiting_injections().count(),
            0,
            "it isn't asked about again"
        );
        assert_eq!(
            keywords(&mut syntax, &rope, text),
            1,
            "nothing is colored in it"
        );
    }

    #[test]
    fn editing_in_steps_highlights_injected_text_as_parsing_the_result_does() {
        let (mut loader, grammar) = rust_with_injections();
        let mut text = String::from("fn a() {}");
        let mut rope = Rope::from(text.as_str());
        let mut syntax = injected_syntax(&mut loader, &grammar, &rope);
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
        ];
        for (find, replacement) in steps {
            let start = text.find(find).expect("every step finds its text");
            let range = start..start + find.len();
            syntax.edit(&rope, &range, replacement);
            rope.replace(range.clone(), replacement);
            text.replace_range(range, replacement);
            settle(&mut loader, &grammar, &rope, &mut syntax);

            let mut fresh = injected_syntax(&mut loader, &grammar, &rope);
            assert_eq!(
                syntax.highlights(&rope, 0..text.len()).collect::<Vec<_>>(),
                fresh.highlights(&rope, 0..text.len()).collect::<Vec<_>>(),
                "after replacing {find:?} with {replacement:?}, in {text:?}"
            );
        }
    }

    /// The Rust grammar with an injections query that says the text of a string is the language
    /// `dup`, and an overlay of the same name over the same text.
    fn rust_overlaid_and_injected_as(name: &str) -> (Loader, Arc<Grammar>) {
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let injections =
            format!("((string_content) @injection.content (#set! injection.language \"{name}\"))");
        let on = [Box::from("string_content")];
        let overlays = [OverlaySource {
            tag: LanguageTag::new("dup"),
            wasm: &wasm,
            highlights: &highlights,
            on: &on,
        }];
        let mut loader = Loader::new().unwrap();
        let grammar = loader
            .load(
                LanguageTag::new("rust"),
                &wasm,
                &highlights,
                injections.as_bytes(),
                &overlays,
            )
            .unwrap();
        (loader, grammar)
    }

    #[test]
    fn an_injection_of_the_grammar_that_overlays_it_is_left_to_the_overlay() {
        let text = "fn a() { let s = \"fn b() {}\"; }";
        let rope = Rope::from(text);

        let (mut loader, grammar) = rust_overlaid_and_injected_as("dup");
        let mut same = Syntax::new(grammar);
        loader.parse(&rope, &mut same).unwrap();
        let (mut loader, grammar) = rust_overlaid_and_injected_as("other");
        let mut other = Syntax::new(grammar);
        loader.parse(&rope, &mut other).unwrap();

        assert_eq!(
            same.waiting_injections().count(),
            0,
            "the overlay parses the text already, and no language by that name could be settled"
        );
        assert_eq!(
            other.waiting_injections().collect::<Vec<_>>(),
            ["other"],
            "a pattern that names another language is kept"
        );
    }

    #[test]
    fn a_layer_for_a_name_the_text_no_longer_uses_is_dropped() {
        let (mut loader, grammar) = rust_with_injections();
        let mut text = String::from("fn a() { let s = \"x\"; }");
        let mut rope = Rope::from(text.as_str());
        let mut syntax = injected_syntax(&mut loader, &grammar, &rope);
        assert_eq!(syntax.ranges_of_trees().len(), 1, "a layer for inner");

        let start = text.find("\"x\"").unwrap();
        syntax.edit(&rope, &(start..start + 3), "1");
        rope.replace(start..start + 3, "1");
        text.replace_range(start..start + 3, "1");
        settle(&mut loader, &grammar, &rope, &mut syntax);

        assert_eq!(
            syntax.ranges_of_trees().len(),
            0,
            "there is no string to name it"
        );
    }

    #[test]
    fn resolving_a_ready_injection_to_none_keeps_invariants() {
        let (mut loader, grammar) = rust_with_injections();
        let rope = Rope::from("fn a() { let s = \"fn b() {}\"; }");
        let mut syntax = injected_syntax(&mut loader, &grammar, &rope);
        assert_eq!(
            syntax.ranges_of_trees().len(),
            1,
            "the inner layer has a tree"
        );

        syntax.resolve_injection("inner", None);
        syntax.check_invariants();
    }
}
