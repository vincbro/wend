use std::{collections::HashMap, fmt, sync::Arc};

use crop::Rope;
use tree_sitter::{
    Language, Parser, Query, WasmStore,
    wasmtime::{self, Engine},
};

use super::{Error, Grammar, Highlight, Injections, LanguageTag, Overlay, Result, Syntax, exports};

/// The grammar of an overlay as `Loader::load` takes it: its compiled wasm, the source of its
/// highlights, and the kinds of the nodes of the grammar it overlays that it parses.
#[derive(Debug, Clone)]
pub struct OverlaySource<'a> {
    pub tag: LanguageTag,
    pub wasm: &'a [u8],
    pub highlights: &'a [u8],
    pub on: &'a [Box<str>],
}

/// Loads grammars and parses with them. It is the one parser that every buffer's tree comes
/// from, and it knows every grammar it loaded.
pub struct Loader {
    parser: Parser,
    grammars: HashMap<LanguageTag, Arc<Grammar>>,
}

impl Loader {
    pub fn new() -> Result<Self> {
        let engine = Engine::new(&wasmtime::Config::new())?;
        let store = WasmStore::new(&engine)?;
        let mut parser = Parser::new();
        parser.set_wasm_store(store)?;
        Ok(Self {
            parser,
            grammars: HashMap::new(),
        })
    }

    /// Loads the grammar of `tag` from its compiled wasm and the source of its highlights
    /// query, with the `overlays` that parse parts of its text, replacing the grammar that was
    /// loaded for `tag` before. Buffers keep the grammar they were given until they are given
    /// the new one. The overlays are remembered only as part of it.
    ///
    /// Fails when the wasm isn't a grammar this tree-sitter can run, when a query doesn't fit its
    /// grammar, or when an overlay names a kind of node that the grammar doesn't have. A failed
    /// load leaves the loader as it was.
    pub fn load(
        &mut self,
        tag: LanguageTag,
        wasm: &[u8],
        highlights: &[u8],
        injections: &[u8],
        overlays: &[OverlaySource<'_>],
    ) -> Result<Arc<Grammar>> {
        let mut grammar = self.compile(tag.clone(), wasm, highlights, injections)?;
        grammar.overlays = overlays
            .iter()
            .map(|source| self.overlay(&grammar, source))
            .collect::<Result<_>>()?;
        if let Some(injections) = &mut grammar.injections {
            injections.skip_overlays(overlays);
        }
        let grammar = Arc::new(grammar);
        self.grammars.insert(tag, Arc::clone(&grammar));
        Ok(grammar)
    }

    /// Loads the grammar of an overlay, with the ids of the kinds it parses in `root`.
    fn overlay(&mut self, root: &Grammar, source: &OverlaySource<'_>) -> Result<Overlay> {
        let kinds = source
            .on
            .iter()
            .map(|kind| {
                // The id of a kind that isn't there is 0, which is the end of the text
                match root.language.id_for_node_kind(kind, true) {
                    0 => Err(Error::UnknownNodeKind {
                        tag: root.tag.clone(),
                        kind: kind.clone(),
                    }),
                    id => Ok(id),
                }
            })
            .collect::<Result<_>>()?;
        let grammar = self.compile(source.tag.clone(), source.wasm, source.highlights, b"")?;
        Ok(Overlay {
            grammar: Arc::new(grammar),
            kinds,
        })
    }

    /// Loads one grammar, with no overlays.
    fn compile(
        &mut self,
        tag: LanguageTag,
        wasm: &[u8],
        highlights: &[u8],
        injections: &[u8],
    ) -> Result<Grammar> {
        let mut store = self
            .parser
            .take_wasm_store()
            .ok_or(Error::MissingWasmStore)?;
        // By the name the grammar goes by inside the wasm, which is not always the language's: a
        // language called `rust_v2` can use the `rust` grammar
        let name = exports::grammar_name(wasm).ok_or(Error::NotAGrammar);
        let language = match name {
            Ok(name) => store.load_language(name, wasm).map_err(Error::from),
            Err(error) => Err(error),
        };
        // Put back before the result is looked at, so a bad grammar can't take the store
        // with it
        self.parser.set_wasm_store(store)?;
        let language = language?;

        let source = str::from_utf8(highlights)?;
        let query = Query::new(&language, source)?;
        let captures = query
            .capture_names()
            .iter()
            .map(|name| Highlight::from_capture(name))
            .collect();

        let injections = Self::injections(&language, injections)?;

        Ok(Grammar {
            tag,
            language,
            query,
            captures,
            injections,
            overlays: Box::default(),
        })
    }

    /// Compiles the injections query of a grammar, none when there is none.
    fn injections(language: &Language, source: &[u8]) -> Result<Option<Injections>> {
        if source.iter().all(u8::is_ascii_whitespace) {
            return Ok(None);
        }
        let query =
            Query::new(language, str::from_utf8(source)?).map_err(Error::InjectionsQuery)?;
        let content = query
            .capture_index_for_name("injection.content")
            .ok_or(Error::InjectionsNoContent)?;
        let language = query.capture_index_for_name("injection.language");
        Ok(Some(Injections {
            query,
            content,
            language,
        }))
    }

    /// Returns the grammar loaded for `tag`, none until it was loaded.
    #[must_use]
    pub fn grammar(&self, tag: &LanguageTag) -> Option<&Arc<Grammar>> {
        self.grammars.get(tag)
    }

    /// Brings the tree of `syntax` up to date with `rope`, the text it describes. Does nothing
    /// when the tree already is.
    pub(crate) fn parse(&mut self, rope: &Rope, syntax: &mut Syntax) -> Result<()> {
        syntax.parse(&mut self.parser, rope)
    }
}

impl fmt::Debug for Loader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loader")
            .field("languages", &self.grammars.keys().collect::<Vec<_>>())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{buffer::Buffer, syntax::tests, test_grammar};

    #[test]
    fn a_language_can_have_another_name_than_its_grammar() {
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let mut loader = Loader::new().unwrap();
        let tag = LanguageTag::new("rust_v2");

        let grammar = loader
            .load(tag.clone(), &wasm, &highlights, b"", &[])
            .unwrap();

        assert_eq!(grammar.tag(), &tag, "the language keeps its own name");
        assert!(loader.grammar(&tag).is_some());
    }

    #[test]
    fn a_failed_load_leaves_the_loader_working() {
        let mut loader = Loader::new().unwrap();
        let tag = LanguageTag::new("rust");
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let (wasm, highlights) = (&wasm[..], &highlights[..]);

        assert!(
            loader
                .load(tag.clone(), b"not wasm", highlights, b"", &[])
                .is_err(),
            "bytes that aren't a grammar are an error"
        );
        assert!(
            loader
                .load(tag.clone(), wasm, b"(not a query", b"", &[])
                .is_err(),
            "a query that doesn't parse is an error"
        );
        assert!(
            loader.grammar(&tag).is_none(),
            "nothing is remembered of a failed load"
        );

        let grammar = loader
            .load(tag.clone(), wasm, highlights, b"", &[])
            .unwrap();
        let mut buffer = Buffer::from("fn a() {}");
        buffer.set_language(Some(tag));
        buffer.attach(&grammar);
        buffer
            .reparse(&mut loader)
            .expect("the wasm store survived the failed loads");
    }

    #[test]
    fn an_overlay_of_a_kind_the_grammar_doesnt_have_is_an_error_and_loads_nothing() {
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let mut loader = Loader::new().unwrap();
        let tag = LanguageTag::new("rust");
        let on = [Box::from("no_such_node")];
        let overlays = [OverlaySource {
            tag: LanguageTag::new("inner"),
            wasm: &wasm,
            highlights: &highlights,
            on: &on,
        }];

        let error = loader
            .load(tag.clone(), &wasm, &highlights, b"", &overlays)
            .unwrap_err();

        assert!(
            matches!(error, Error::UnknownNodeKind { .. }),
            "a typo in `on` is said, and not left as an overlay that parses nothing: {error:?}"
        );
        assert!(loader.grammar(&tag).is_none(), "nothing is remembered");
        assert!(
            loader.grammar(&LanguageTag::new("inner")).is_none(),
            "an overlay is part of the grammar it overlays and nothing alone"
        );
    }

    #[test]
    fn an_injections_query_is_compiled_with_the_grammar_and_must_say_the_content() {
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let mut loader = Loader::new().unwrap();
        let tag = LanguageTag::new("rust");
        let load = |loader: &mut Loader, injections: &[u8]| {
            loader.load(tag.clone(), &wasm, &highlights, injections, &[])
        };

        assert!(
            load(&mut loader, b"((string_content) @injection.content)").is_ok(),
            "a query that finds the content is enough"
        );
        assert!(load(&mut loader, b"").is_ok(), "no injections is no query");
        assert!(
            load(&mut loader, b" \n").is_ok(),
            "and a file that is only white space is none either"
        );
        assert!(
            matches!(
                load(&mut loader, b"(string_content) @other"),
                Err(Error::InjectionsNoContent)
            ),
            "a query that never says what to parse finds nothing, which is a mistake"
        );
        assert!(
            matches!(
                load(&mut loader, b"(no_such_node) @injection.content"),
                Err(Error::InjectionsQuery(_))
            ),
            "a query that doesn't fit the grammar is an error"
        );
    }

    #[test]
    fn plain_text_parses_to_nothing() {
        let (mut loader, _) = tests::rust();
        let mut buffer = Buffer::from("fn a() {}");
        buffer.reparse(&mut loader).unwrap();
        assert_eq!(buffer.highlights(0..9).count(), 0, "no syntax, no colors");
    }
}
