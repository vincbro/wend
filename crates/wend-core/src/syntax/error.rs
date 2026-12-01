use std::{result, str};

use tree_sitter::wasmtime;

use crate::syntax::LanguageTag;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("loading the grammar from wasm failed")]
    Wasm(#[from] tree_sitter::WasmError),
    #[error("the wasm runtime failed")]
    WasmTime(#[from] wasmtime::Error),
    #[error("the parser rejected the grammar")]
    Language(#[from] tree_sitter::LanguageError),
    #[error("the highlights query is invalid")]
    Query(#[from] tree_sitter::QueryError),
    #[error("the injections query is invalid")]
    InjectionsQuery(#[source] tree_sitter::QueryError),
    /// An injections query that never says which node to parse finds nothing, which is a
    /// mistake in the query file and not a language with no injections.
    #[error("the injections query has no `@injection.content` capture, so it parses nothing")]
    InjectionsNoContent,
    #[error("the ranges an overlay parses are not valid")]
    IncludedRanges(#[from] tree_sitter::IncludedRangesError),
    /// An overlay says it parses the nodes of a kind that the grammar it overlays doesn't have,
    /// which is a typo in the config and would leave the overlay parsing nothing.
    #[error("the {} grammar has no named node `{kind}`, which an overlay of it parses", .tag.as_str())]
    UnknownNodeKind { tag: LanguageTag, kind: Box<str> },
    /// A grammar exports a `tree_sitter_<name>` function, which is how tree-sitter finds it.
    #[error("the wasm exports no `tree_sitter_<name>` function, so it is not a grammar")]
    NotAGrammar,
    /// `Loader::new` gives the parser a store and `load` always puts it back, so this only
    /// happens if one of them is wrong.
    #[error("the parser has no wasm store")]
    MissingWasmStore,
    #[error("the highlights query is not valid utf-8")]
    InvalidUtf8(#[from] str::Utf8Error),
    /// `Parser::parse_with_options` gave no tree. With a language set and no progress
    /// callback that shouldn't happen, but a grammar trapping inside wasm could cause it.
    #[error("parsing {} stopped without a tree", .0.as_str())]
    ParseStopped(LanguageTag),
}

pub type Result<T> = result::Result<T, Error>;
