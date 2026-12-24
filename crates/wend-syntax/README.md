# wend-syntax

The syntax of the text of [wend](../../README.md)'s text boxes: tree-sitter grammars compiled to wasm, the languages one text is written in at once, and an incremental parse that follows the edits of a text. What comes out of it is colour: byte ranges and the style `Tag` of the theme each one is, painted on a [`wend-text`](../wend-text/README.md) text. It runs no tools and reads no files, so it knows no config: whoever uses it brings the bytes of the grammars. Only the grammar helper of
the `testing` feature reads one, the pinned revisions in `config/default.toml`.

- A `Loader` compiles a grammar from its wasm and its queries, with the overlays that parse parts of its text, and parses with it.
- A `Highlighter` is the syntax of one buffer. It is held next to the buffer by whoever owns it, follows the buffer's edits and pushes the colours of the bytes in view to the text that shows it.

## Example

```rust
use wend_syntax::{Highlighter, LanguageTag, Loader};
use wend_text::{buffer::Buffer, text::Text};

// The compiled grammar and its highlights query are read by the caller
fn highlight(
    text: &mut Text,
    highlighter: &mut Highlighter,
    loader: &mut Loader,
    (wasm, highlights): (&[u8], &[u8]),
) -> wend_syntax::Result<()> {
    let rust = LanguageTag::new("rust");
    let grammar = loader.load(rust.clone(), wasm, highlights, b"", &[])?;
    highlighter.set_language(Some(rust));
    highlighter.attach(&grammar);
    highlighter.reparse(text.buffer(), loader)?;
    // After the text is laid out and before it is drawn
    highlighter.push(text);
    Ok(())
}

// A language with no grammar attached yet is plain text, and there is nothing to parse
let mut loader = Loader::new()?;
let mut highlighter = Highlighter::new();
highlighter.set_language(Some(LanguageTag::new("rust")));
assert!(!highlighter.reparse(&Buffer::from("fn main() {}"), &mut loader)?);
# Ok::<(), wend_syntax::Error>(())
```

## Tests and benchmarks

The tests and the benchmarks parse with real grammars, which aren't in the repository: `just grammars` builds them into the cache. `just bench-syntax` times the layers on their own, on the same documents as `just bench-latency`.

The `testing` feature turns on `wend_syntax::testing`: those grammars, loaders that have them, the documents of the benchmarks, and what a test of a holder reads of a `Highlighter`. A build of wend leaves it out.
