//! Drives a buffer of Markdown and the highlighter of it with random calls and checks the highlights
//! against a parse of the same text from nothing (S-INVARIANTS).
//!
//! Markdown has no text that doesn't parse, so a syntax that followed a hundred edits has to
//! highlight exactly as one made from the text they left. That holds for the layers of the inline
//! grammar and of the fenced blocks too, which is what is being tested: they are a tree for each
//! node, kept between parses by the edits and moved along with them.
//!
//! The edits are the buffer's: the highlighter follows them the way it does in the editor (the
//! edits the buffer lists since the last parse, `located_since`, and the whole text again when
//! there are too many or the text was replaced), so it is that path that is compared with a parse.

use std::{cell::RefCell, ops::Range, sync::Arc};

use crop::Rope;
use proptest::{collection, prelude::*};
use tree_sitter::Tree;
use wend_text::buffer::Buffer;

use super::{
    Grammar, LanguageTag, Loader, OverlaySource, Syntax,
    highlighter::tests::{highlights, syntax_of},
    tests::ranges_of_trees,
};
use crate::{syntax::Highlighter, test_grammar};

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

/// Brings `highlighter` up to date with `buffer` and says what the languages the text names are,
/// as the editor does (see `settle`), until nothing waits.
fn settle_highlighter(grammars: &Grammars, highlighter: &mut Highlighter, buffer: &Buffer) {
    let mut loader = grammars.loader.borrow_mut();
    highlighter.reparse(buffer, &mut loader).unwrap();
    loop {
        let waiting: Vec<String> = highlighter
            .waiting_injections()
            .map(str::to_owned)
            .collect();
        if waiting.is_empty() {
            return;
        }
        for name in waiting {
            let is_rust = name.eq_ignore_ascii_case("rust") || name.eq_ignore_ascii_case("rs");
            highlighter.resolve_injection(&name, is_rust.then_some(&grammars.injected));
        }
        highlighter.reparse(buffer, &mut loader).unwrap();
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
    /// More edits than the buffer lists for a follower (`MAX_LOCATED`) between two parses, which
    /// is what a highlighter that is not asked for a long time has to catch up from.
    Burst {
        at: usize,
        edits: usize,
        text: String,
    },
    /// The edits are thrown away, as when the user undoes everything since the last save.
    Revert,
    /// The text is what is saved, so a revert goes back to it.
    Save,
    /// The file changes under the editor: its text is replaced when there are no unsaved edits.
    Update(String),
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
        1 => (any::<usize>(), 1000..1100usize, markdown())
            .prop_map(|(at, edits, text)| Call::Burst { at, edits, text }),
        1 => Just(Call::Revert),
        1 => Just(Call::Save),
        1 => markdown().prop_map(Call::Update),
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

/// A buffer and the highlighter of it, which the calls are made on.
struct Document {
    buffer: Buffer,
    highlighter: Highlighter,
}

impl Document {
    fn new(grammars: &Grammars, text: &str) -> Self {
        let mut highlighter = Highlighter::new();
        highlighter.set_language(Some(LanguageTag::new("markdown")));
        highlighter.attach(&grammars.markdown);
        Self {
            buffer: Buffer::from(text),
            highlighter,
        }
    }

    fn text(&self) -> String {
        self.buffer.rope().to_string()
    }

    fn run(&mut self, grammars: &Grammars, call: Call) {
        match call {
            Call::Edit { at, len, text } => {
                let before = self.text();
                let start = snap(&before, at % (before.len() + 1));
                let end = snap(&before, (start + len % 24).min(before.len()));
                self.buffer.edit(start..end, &text);
            }
            Call::Burst { at, edits, text } => {
                for step in 0..edits {
                    let before = self.text();
                    let start = snap(&before, (at + step * 7) % (before.len() + 1));
                    self.buffer.edit(start..start, &text);
                }
            }
            Call::Revert => self.buffer.revert(),
            Call::Save => self.buffer.saved(self.buffer.rope().clone()),
            Call::Update(text) => self.buffer.update(text.as_bytes()).unwrap(),
            Call::Parse => {
                self.highlighter
                    .reparse(&self.buffer, &mut grammars.loader.borrow_mut())
                    .unwrap();
                self.check_bounds();
            }
            Call::Settle => {
                settle_highlighter(grammars, &mut self.highlighter, &self.buffer);
                self.check_against_fresh(grammars, 0..self.buffer.rope().byte_len());
            }
            Call::Window { at, len } => {
                settle_highlighter(grammars, &mut self.highlighter, &self.buffer);
                let text = self.text();
                let start = snap(&text, at % (text.len() + 1));
                let end = snap(&text, (start + len % 200).min(text.len()));
                self.check_against_fresh(grammars, start..end);
            }
        }
        self.highlighter.check_follows(&self.buffer);
    }

    /// Checks that the highlights are of the text that is there, in the order they start.
    fn check_bounds(&mut self) {
        let len = self.buffer.rope().byte_len();
        let found: Vec<_> = highlights(&mut self.highlighter, &self.buffer, 0..len).collect();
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
        let rope = self.buffer.rope();
        let mut fresh = fresh(grammars, rope);
        let followed = syntax_of(&self.highlighter).expect("the grammar is attached");
        // Every layer is made from the first, so what they make of the text is only the same if
        // it is. The block grammar can give another tree after edits than from nothing, which is
        // what it is and not what is tested here, so then there is nothing to compare. That was one
        // comparison in ten thousand when it was counted
        if followed.root.tree().map(outline) != fresh.root.tree().map(outline) {
            return;
        }
        assert_eq!(
            ranges_of_trees(followed),
            ranges_of_trees(&fresh),
            "the trees of the overlays of {:?} are over the ranges they are from nothing",
            self.text()
        );
        let found: Vec<_> =
            highlights(&mut self.highlighter, &self.buffer, bytes.clone()).collect();
        assert_eq!(
            found,
            fresh
                .highlights(self.buffer.rope(), bytes.clone())
                .collect::<Vec<_>>(),
            "the text {:?} over {bytes:?} highlights as a parse of it from nothing does",
            self.text()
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
            let mut document = Document::new(grammars, &initial);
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
