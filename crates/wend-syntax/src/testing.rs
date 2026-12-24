//! What the tests of the syntax and of what holds a highlighter share, behind the `testing`
//! feature: the grammars that `just grammars` builds, loaders that have them, the documents of
//! the benches, and what a test reads of a highlighter.

use std::{cell::RefCell, sync::Arc};

pub use crate::highlighter::testing::{epoch, highlights, is_current};
use crate::{Grammar, LanguageTag, Loader, OverlaySource};

pub mod documents;
pub mod grammar;

/// A loader that has the Rust grammar, and that grammar.
///
/// # Panics
///
/// If the grammar isn't built, see `grammar`, or doesn't load.
#[must_use]
pub fn rust() -> (Loader, Arc<Grammar>) {
    let (wasm, highlights) = grammar::rust_grammar().expect("the grammar of the tests is built");
    let mut loader = Loader::new().expect("the wasm engine starts on every platform");
    let grammar = loader
        .load(LanguageTag::new("rust"), &wasm, &highlights, b"", &[])
        .expect("the grammar `just grammars` builds is one this tree-sitter runs");
    (loader, grammar)
}

/// A loader and the Rust grammar, overlaid by Rust itself over what is inside a string, so
/// that the text of a string is highlighted as code as well. Its injections say the same
/// text is written in the language `inner`, which a test says is Rust.
fn rust_in_strings() -> (Loader, Arc<Grammar>) {
    let (wasm, highlights) = grammar::rust_grammar().expect("the grammar of the tests is built");
    let mut loader = Loader::new().expect("the wasm engine starts on every platform");
    let on = [Box::from("string_content")];
    let overlays = [OverlaySource {
        tag: LanguageTag::new("rust_in_strings"),
        wasm: &wasm,
        highlights: &highlights,
        on: &on,
    }];
    let injections = b"((string_content) @injection.content (#set! injection.language \"inner\"))";
    let grammar = loader
        .load(
            LanguageTag::new("rust"),
            &wasm,
            &highlights,
            injections,
            &overlays,
        )
        .expect("the grammar `just grammars` builds is one this tree-sitter runs");
    (loader, grammar)
}

thread_local! {
    static RUST_IN_STRINGS: (RefCell<Loader>, Arc<Grammar>) = {
        let (loader, grammar) = rust_in_strings();
        (RefCell::new(loader), grammar)
    };
}

/// Runs `test` with the Rust grammar overlaid by Rust inside its strings, and its loader, which
/// each thread builds once, as loading two grammars takes far longer than a test case.
///
/// # Panics
///
/// If the grammar isn't built or doesn't load, or `test` is run from inside another.
pub fn with_rust_in_strings<R>(test: impl FnOnce(&mut Loader, &Arc<Grammar>) -> R) -> R {
    RUST_IN_STRINGS.with(|(loader, grammar)| test(&mut loader.borrow_mut(), grammar))
}
