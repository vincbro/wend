use std::{path::Path, sync::Arc};

use crop::Rope;
use wend_text::{
    buffer,
    buffer::{Buffer, Change},
};

use crate::{
    FilePath,
    syntax::{Grammar, Highlighter, LanguageTag},
};

/// The file a document is of: the path it is known by, and the name it was asked for by, which
/// is the one the user is shown.
#[derive(Debug, Clone)]
pub(in crate::editor) struct Named {
    pub(in crate::editor) path: FilePath,
    pub(in crate::editor) name: Box<Path>,
}

/// A buffer, its highlighter and the file it came from, which a buffer doesn't know. A document
/// without a path was never loaded from one.
///
/// The highlighter is the one of the buffer, held next to it: they move together, and a
/// buffer is parsed and highlighted by no other.
#[derive(Debug)]
pub(super) struct Document {
    file: Option<Named>,
    buffer: Buffer,
    highlighter: Highlighter,
}

impl Document {
    pub(super) fn new(file: Option<Named>, buffer: Buffer, highlighter: Highlighter) -> Self {
        Self {
            file,
            buffer,
            highlighter,
        }
    }

    pub(super) fn path(&self) -> Option<&FilePath> {
        self.file.as_ref().map(|file| &file.path)
    }

    pub(super) fn name(&self) -> Option<&Path> {
        self.file.as_ref().map(|file| &*file.name)
    }

    /// Gives the document another file, or its first.
    pub(super) fn set_file(&mut self, file: Named) {
        self.file = Some(file);
    }

    /// Takes what was saved of the text, see `Buffer::saved`.
    pub(super) fn saved(&mut self, rope: Rope) {
        self.buffer.saved(rope);
    }

    pub(super) fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub(super) fn highlighter(&self) -> &Highlighter {
        &self.highlighter
    }

    /// The language the text is written in, whether or not its grammar is loaded yet.
    pub(super) fn language(&self) -> Option<&LanguageTag> {
        self.highlighter.language()
    }

    /// Takes in the new contents of the file, see `Buffer::update`.
    pub(super) fn update(&mut self, bytes: &[u8]) -> buffer::Result<()> {
        self.buffer.update(bytes)
    }

    /// Replaces the contents of `out` with pending changes, reusing allocations, see
    /// `Buffer::drain_changes`.
    pub(super) fn drain_changes<'a>(&mut self, out: &'a mut Vec<Change>) -> Option<&'a [Change]> {
        self.buffer.drain_changes(out)
    }

    /// Gives the highlighter of the buffer `grammar`, see `Highlighter::attach`.
    pub(super) fn attach(&mut self, grammar: &Arc<Grammar>) {
        self.highlighter.attach(grammar);
    }

    /// Gives up the path, the buffer and its highlighter.
    pub(super) fn into_parts(self) -> (Option<Named>, Buffer, Highlighter) {
        (self.file, self.buffer, self.highlighter)
    }
}
