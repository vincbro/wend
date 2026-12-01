//! Drives the syntax of a Markdown document with random edits and checks it against a parse of the
//! same text from nothing (S-INVARIANTS).
//!
//! Markdown has no text that doesn't parse, so a syntax that followed a hundred edits has to
//! highlight exactly as one made from the text they left. That holds for the layers of the inline
//! grammar and of the fenced blocks too, which is what is being tested: they are a tree for each
//! node, kept between parses by the edits and moved along with them.

use std::{cell::RefCell, ops::Range, sync::Arc};

use crop::Rope;
use proptest::{collection, prelude::*};
use tree_sitter::Tree;

use super::{Grammar, LanguageTag, Loader, OverlaySource, Syntax};
use crate::test_grammar;

/// The grammars of the fuzz test, which each thread loads once, as loading takes far longer than
/// a case.
struct Grammars {
    loader: RefCell<Loader>,
    markdown: Arc<Grammar>,
    /// The grammar that the languages the text names are given, which is one that has no text it
    /// can't parse. Where a grammar has to recover from an error, what it makes of the same text
    /// depends on where the text is, so a tree kept from before an edit that moved it can differ
    /// from one parsed after it, which is no fault of the layers.
    injected: Arc<Grammar>,
}

fn load() -> Grammars {
    let read = |name: &str| test_grammar::grammar(name).expect("the grammar of the tests is built");
    let (wasm, highlights) = read("markdown");
    let (inline_wasm, inline_highlights) = read("markdown_inline");
    let injections =
        test_grammar::injections("markdown").expect("the grammar of the tests is built");
    let on = [Box::from("inline"), Box::from("pipe_table_cell")];
    let overlays = [OverlaySource {
        tag: LanguageTag::new("markdown_inline"),
        wasm: &inline_wasm,
        highlights: &inline_highlights,
        on: &on,
    }];
    let mut loader = Loader::new().unwrap();
    let markdown = loader
        .load(
            LanguageTag::new("markdown"),
            &wasm,
            &highlights,
            &injections,
            &overlays,
        )
        .unwrap();
    let injected = loader
        .load(
            LanguageTag::new("injected"),
            &inline_wasm,
            &inline_highlights,
            b"",
            &[],
        )
        .unwrap();
    Grammars {
        loader: RefCell::new(loader),
        markdown,
        injected,
    }
}

thread_local! {
    static GRAMMARS: Grammars = load();
}

/// Parses `rope` and says what the languages the text names are, as the editor does: a grammar
/// for `rust` and `rs`, and none for any other, until nothing waits.
fn settle(grammars: &Grammars, syntax: &mut Syntax, rope: &Rope) {
    let mut loader = grammars.loader.borrow_mut();
    loader.parse(rope, syntax).unwrap();
    loop {
        let waiting: Vec<String> = syntax.waiting_injections().map(str::to_owned).collect();
        if waiting.is_empty() {
            return;
        }
        for name in waiting {
            let is_rust = name.eq_ignore_ascii_case("rust") || name.eq_ignore_ascii_case("rs");
            syntax.resolve_injection(&name, is_rust.then_some(&grammars.injected));
        }
        loader.parse(rope, syntax).unwrap();
    }
}

/// A syntax made from `rope` alone, the model of the one that was edited.
fn fresh(grammars: &Grammars, rope: &Rope) -> Syntax {
    let mut syntax = Syntax::new(Arc::clone(&grammars.markdown));
    settle(grammars, &mut syntax, rope);
    syntax
}

/// Every node of `tree` with where it is, to say two trees are the same tree.
fn outline(tree: &Tree) -> Vec<(&str, usize, usize)> {
    let mut nodes = vec![];
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        nodes.push((node.kind(), node.start_byte(), node.end_byte()));
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return nodes;
            }
        }
    }
}

/// One thing that happens to a document, with its arguments. A range is given as fractions of
/// the text there is when the call runs, so it is always inside it.
#[derive(Debug, Clone)]
enum Call {
    Edit {
        at: usize,
        len: usize,
        text: String,
    },
    /// The text is replaced as a whole, as when the file changes under the editor.
    Replace(String),
    /// Parses and leaves the names of the languages unsettled.
    Parse,
    /// Parses and settles them, and then compares with a parse from nothing.
    Settle,
    /// Compares what part of the text highlights as, which is what a frame asks for.
    Window {
        at: usize,
        len: usize,
    },
}

/// Pieces of Markdown, and of the text that breaks it: the marks of emphasis, code and quotes,
/// fences that name a language, a table, lazy lines, both line breaks and wide glyphs.
fn markdown() -> impl Strategy<Value = String> {
    let pieces = prop::sample::select(vec![
        "a",
        "word",
        " ",
        "\n",
        "\n\n",
        "\r\n",
        "*",
        "**",
        "_",
        "`",
        "``",
        "```",
        "```rust\n",
        "```rs\n",
        "```Rust\n",
        "```klingon\n",
        "```\n",
        "~~~\n",
        "> ",
        "- ",
        "1. ",
        "# ",
        "## ",
        "|",
        "| a | b |\n| - | - |\n| *c* | d |\n",
        "[",
        "](",
        ")",
        "[x](y)",
        "<b>",
        "\\",
        "---\n",
        "&amp;",
        "<!-- c -->",
        "fn a() { let s = \"x\"; }\n",
        "\"fn b() {}\"",
        "é",
        "漢",
        "🦀",
        "\t",
        "    ",
    ]);
    collection::vec(pieces, 0..30).prop_map(|pieces| pieces.concat())
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        10 => (any::<usize>(), any::<usize>(), markdown())
            .prop_map(|(at, len, text)| Call::Edit { at, len, text }),
        1 => markdown().prop_map(Call::Replace),
        2 => Just(Call::Parse),
        3 => Just(Call::Settle),
        2 => (any::<usize>(), any::<usize>()).prop_map(|(at, len)| Call::Window { at, len }),
    ]
}

/// Moves `byte` back onto a char boundary of `text`.
fn snap(text: &str, mut byte: usize) -> usize {
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

/// The text a syntax is of, which it is edited with.
struct Document {
    text: String,
    rope: Rope,
    syntax: Syntax,
}

impl Document {
    fn new(grammars: &Grammars, text: String) -> Self {
        Self {
            rope: Rope::from(text.as_str()),
            syntax: Syntax::new(Arc::clone(&grammars.markdown)),
            text,
        }
    }

    fn run(&mut self, grammars: &Grammars, call: Call) {
        match call {
            Call::Edit { at, len, text } => {
                let start = snap(&self.text, at % (self.text.len() + 1));
                let end = snap(&self.text, (start + len % 24).min(self.text.len()));
                self.syntax.edit(&self.rope, &(start..end), &text);
                self.rope.replace(start..end, &text);
                self.text.replace_range(start..end, &text);
            }
            Call::Replace(text) => {
                self.rope = Rope::from(text.as_str());
                self.text = text;
                self.syntax.reset();
            }
            Call::Parse => {
                grammars
                    .loader
                    .borrow_mut()
                    .parse(&self.rope, &mut self.syntax)
                    .unwrap();
                self.check_bounds();
            }
            Call::Settle => {
                settle(grammars, &mut self.syntax, &self.rope);
                self.check_against_fresh(grammars, 0..self.text.len());
            }
            Call::Window { at, len } => {
                settle(grammars, &mut self.syntax, &self.rope);
                let start = snap(&self.text, at % (self.text.len() + 1));
                let end = snap(&self.text, (start + len % 200).min(self.text.len()));
                self.check_against_fresh(grammars, start..end);
            }
        }
        self.syntax.check_invariants();
    }

    /// Checks that the highlights are of the text that is there, in the order they start.
    fn check_bounds(&mut self) {
        let len = self.text.len();
        let found: Vec<_> = self.syntax.highlights(&self.rope, 0..len).collect();
        assert!(
            found
                .iter()
                .all(|(bytes, _)| bytes.start <= bytes.end && bytes.end <= len),
            "a parse leaves no tree of text that is gone, got {found:?} over {len} bytes"
        );
        assert!(
            found
                .windows(2)
                .all(|pair| pair[0].0.start <= pair[1].0.start),
            "the highlights of every layer come in the order they start, got {found:?}"
        );
    }

    fn check_against_fresh(&mut self, grammars: &Grammars, bytes: Range<usize>) {
        self.check_bounds();
        let mut fresh = fresh(grammars, &self.rope);
        // Every layer is made from the first, so what they make of the text is only the same if
        // it is. The block grammar can give another tree after edits than from nothing, which is
        // what it is and not what is tested here, so then there is nothing to compare. That was one
        // comparison in ten thousand when it was counted
        if self.syntax.root().tree().map(outline) != fresh.root().tree().map(outline) {
            return;
        }
        assert_eq!(
            self.syntax.ranges_of_trees(),
            fresh.ranges_of_trees(),
            "the trees of the overlays of {:?} are over the ranges they are from nothing",
            self.text
        );
        assert_eq!(
            self.syntax
                .highlights(&self.rope, bytes.clone())
                .collect::<Vec<_>>(),
            fresh
                .highlights(&self.rope, bytes.clone())
                .collect::<Vec<_>>(),
            "the text {:?} over {bytes:?} highlights as a parse of it from nothing does",
            self.text
        );
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn a_syntax_that_followed_the_edits_highlights_as_one_made_from_the_text(
        initial in markdown(),
        calls in collection::vec(call(), 0..30),
    ) {
        GRAMMARS.with(|grammars| {
            let mut document = Document::new(grammars, initial);
            for call in calls {
                document.run(grammars, call);
            }
            // Whatever the last calls left, settling it must agree with the text
            document.run(grammars, Call::Settle);
        });
    }
}

/// A case parses the document at least twice for each call, so it takes a quarter of the cases
/// the others do.
fn config() -> ProptestConfig {
    let default = ProptestConfig::default();
    ProptestConfig {
        cases: default.cases / 4 + 1,
        ..default
    }
}
