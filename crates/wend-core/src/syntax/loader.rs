use std::{collections::HashMap, fmt, sync::Arc};

use crop::Rope;
use tree_sitter::{
    Parser, Query, WasmStore,
    wasmtime::{self, Engine},
};

use super::{Error, Grammar, Highlight, LanguageTag, Result, Syntax, exports};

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
    /// query, replacing the grammar that was loaded for `tag` before. Buffers keep the grammar
    /// they were given until they are given the new one.
    ///
    /// Fails when the wasm isn't a grammar this tree-sitter can run, or when the query
    /// doesn't fit the grammar. A failed load leaves the loader as it was.
    pub fn load(
        &mut self,
        tag: LanguageTag,
        wasm: &[u8],
        highlights: &[u8],
    ) -> Result<Arc<Grammar>> {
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

        let grammar = Arc::new(Grammar {
            tag: tag.clone(),
            language,
            query,
            captures,
        });
        self.grammars.insert(tag, Arc::clone(&grammar));
        Ok(grammar)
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

        let grammar = loader.load(tag.clone(), &wasm, &highlights).unwrap();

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
            loader.load(tag.clone(), b"not wasm", highlights).is_err(),
            "bytes that aren't a grammar are an error"
        );
        assert!(
            loader.load(tag.clone(), wasm, b"(not a query").is_err(),
            "a query that doesn't parse is an error"
        );
        assert!(
            loader.grammar(&tag).is_none(),
            "nothing is remembered of a failed load"
        );

        let grammar = loader.load(tag.clone(), wasm, highlights).unwrap();
        let mut buffer = Buffer::from("fn a() {}");
        buffer.set_language(Some(tag));
        buffer.attach(&grammar);
        buffer
            .reparse(&mut loader)
            .expect("the wasm store survived the failed loads");
    }

    #[test]
    fn plain_text_parses_to_nothing() {
        let (mut loader, _) = tests::rust();
        let mut buffer = Buffer::from("fn a() {}");
        buffer.reparse(&mut loader).unwrap();
        assert_eq!(buffer.highlights(0..9).count(), 0, "no syntax, no colors");
    }
}
