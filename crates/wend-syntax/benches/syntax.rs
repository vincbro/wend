//! The syntax layers on their own, over documents of each kind and of growing size, with no
//! editor around them (`just bench-latency` times them behind a key press).
//!
//! - `open` parses a document from nothing, which is what a file that arrives costs.
//! - `type_start` and `type_end` type a letter there and take it back, with a parse after each.
//! - `page` asks for the colours of one screen of a parsed document.

use std::sync::Arc;

use criterion::{BatchSize, BenchmarkId, Criterion, SamplingMode};
use wend_syntax::{
    Grammar, Highlighter, LanguageTag, Loader, OverlaySource,
    testing::{documents::Kind, grammar},
};
use wend_term::frame::{Area, Rect};
use wend_text::{
    buffer::Buffer,
    text::{Text, TextSettings},
};

/// File sizes in bytes.
const SIZES: [usize; 2] = [100_000, 1_000_000];

/// A common terminal size.
const COLS: u16 = 120;
const ROWS: u16 = 40;

/// The loader and the grammars of the documents.
struct Grammars {
    loader: Loader,
    rust: Arc<Grammar>,
    markdown: Arc<Grammar>,
}

impl Grammars {
    fn load() -> Self {
        let read =
            |name: &str| grammar::grammar(name).expect("the grammar of the benches is built");
        let mut loader = Loader::new().expect("the wasm engine starts on every platform");
        let (wasm, highlights) = read("rust");
        let rust = loader
            .load(LanguageTag::new("rust"), &wasm, &highlights, b"", &[])
            .expect("the grammar `just grammars` builds loads");
        let (wasm, highlights) = read("markdown");
        let (inline_wasm, inline_highlights) = read("markdown_inline");
        let injections =
            grammar::injections("markdown").expect("the grammar of the benches is built");
        let on = [Box::from("inline"), Box::from("pipe_table_cell")];
        let overlays = [OverlaySource {
            tag: LanguageTag::new("markdown_inline"),
            wasm: &inline_wasm,
            highlights: &inline_highlights,
            on: &on,
        }];
        let markdown = loader
            .load(
                LanguageTag::new("markdown"),
                &wasm,
                &highlights,
                &injections,
                &overlays,
            )
            .expect("the grammar `just grammars` builds loads");
        Self {
            loader,
            rust,
            markdown,
        }
    }

    /// A highlighter of a document of `kind`, with its grammar and no parse.
    fn highlighter(&self, kind: Kind) -> Highlighter {
        let grammar = match kind {
            Kind::Rust => &self.rust,
            Kind::Prose | Kind::Fences | Kind::Tiny | Kind::Giant => &self.markdown,
        };
        let mut highlighter = Highlighter::new();
        highlighter.set_language(Some(grammar.tag().clone()));
        highlighter.attach(grammar);
        highlighter
    }

    /// Parses until no language the text names waits to be told what it is, as the editor does.
    fn parse(&mut self, highlighter: &mut Highlighter, buffer: &Buffer) {
        loop {
            highlighter
                .reparse(buffer, &mut self.loader)
                .expect("a document of the benches parses");
            let waiting: Vec<String> = highlighter
                .waiting_injections()
                .map(str::to_owned)
                .collect();
            if waiting.is_empty() {
                return;
            }
            for name in waiting {
                let rust = (name == "rust").then_some(&self.rust);
                highlighter.resolve_injection(&name, rust);
            }
        }
    }
}

fn open(criterion: &mut Criterion, grammars: &mut Grammars) {
    let mut group = criterion.benchmark_group("open");
    group.sample_size(10).sampling_mode(SamplingMode::Flat);
    for kind in Kind::ALL {
        for size in SIZES {
            let buffer = Buffer::from(kind.text(size).as_str());
            let fresh = grammars.highlighter(kind);
            group.bench_function(BenchmarkId::new(kind.name(), size), |bencher| {
                bencher.iter_batched_ref(
                    || fresh.clone(),
                    |highlighter| grammars.parse(highlighter, &buffer),
                    BatchSize::PerIteration,
                );
            });
        }
    }
    group.finish();
}

/// Types a letter at the byte `at` and deletes it again, parsing after each as after a key.
fn type_and_take_back(
    grammars: &mut Grammars,
    highlighter: &mut Highlighter,
    buffer: &mut Buffer,
    at: usize,
) {
    buffer.edit(at..at, "x");
    grammars.parse(highlighter, buffer);
    buffer.edit(at..at + 1, "");
    grammars.parse(highlighter, buffer);
}

/// Times a letter typed and taken back, at the byte `at` picks in the document.
fn typing(
    criterion: &mut Criterion,
    grammars: &mut Grammars,
    name: &str,
    at: impl Fn(&Buffer) -> usize,
) {
    let mut group = criterion.benchmark_group(name);
    group.sample_size(10).sampling_mode(SamplingMode::Flat);
    for kind in Kind::ALL {
        for size in SIZES {
            let mut buffer = Buffer::from(kind.text(size).as_str());
            let mut highlighter = grammars.highlighter(kind);
            grammars.parse(&mut highlighter, &buffer);
            let at = at(&buffer);
            group.bench_function(BenchmarkId::new(kind.name(), size), |bencher| {
                bencher.iter(|| type_and_take_back(grammars, &mut highlighter, &mut buffer, at));
            });
        }
    }
    group.finish();
}

/// Asks for the colours of the bytes in view, which `push` would otherwise still have.
fn colour_again(highlighter: &mut Highlighter, text: &mut Text) {
    highlighter.forget();
    highlighter.push(text);
}

fn page(criterion: &mut Criterion, grammars: &mut Grammars) {
    let mut group = criterion.benchmark_group("page");
    let rect = Rect::new(0, 0, Area::new(COLS, ROWS));
    for kind in Kind::ALL {
        for size in SIZES {
            let mut text = Text::new(rect, TextSettings::default());
            text.open_buffer(Buffer::from(kind.text(size).as_str()));
            text.lay_out(rect);
            let mut highlighter = grammars.highlighter(kind);
            grammars.parse(&mut highlighter, text.buffer());
            group.bench_function(BenchmarkId::new(kind.name(), size), |bencher| {
                bencher.iter(|| colour_again(&mut highlighter, &mut text));
            });
        }
    }
    group.finish();
}

fn benches(criterion: &mut Criterion) {
    let mut grammars = Grammars::load();
    open(criterion, &mut grammars);
    typing(criterion, &mut grammars, "type_start", |_| 0);
    typing(criterion, &mut grammars, "type_end", |buffer| {
        buffer.rope().byte_len()
    });
    page(criterion, &mut grammars);
}

criterion::criterion_group!(syntax, benches);
criterion::criterion_main!(syntax);
