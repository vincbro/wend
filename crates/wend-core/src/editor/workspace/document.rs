use std::{path::Path, sync::Arc};

use crop::Rope;

use crate::{
    FilePath,
    buffer::{self, Buffer, Change},
    syntax::Grammar,
};

/// The file a document is of: the path it is known by, and the name it was asked for by, which
/// is the one the user is shown.
#[derive(Debug, Clone)]
pub(in crate::editor) struct Named {
    pub(in crate::editor) path: FilePath,
    pub(in crate::editor) name: Box<Path>,
}

/// A buffer and the file it came from, which a buffer doesn't know. A document without a path
/// was never loaded from one.
#[derive(Debug)]
pub(super) struct Document {
    file: Option<Named>,
    buffer: Buffer,
}

impl Document {
    pub(super) fn new(file: Option<Named>, buffer: Buffer) -> Self {
        Self { file, buffer }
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

    /// Takes in the new contents of the file, see `Buffer::update`.
    pub(super) fn update(&mut self, bytes: &[u8]) -> buffer::Result<()> {
        self.buffer.update(bytes)
    }

    /// Replaces the contents of `out` with pending changes, reusing allocations, see
    /// `Buffer::drain_changes`.
    pub(super) fn drain_changes<'a>(&mut self, out: &'a mut Vec<Change>) -> Option<&'a [Change]> {
        self.buffer.drain_changes(out)
    }

    /// Gives the buffer `grammar`, see `Buffer::attach`.
    pub(super) fn attach(&mut self, grammar: &Arc<Grammar>) {
        self.buffer.attach(grammar);
    }

    /// Hands out the buffer to change, for tests that set one up by hand. The editor changes a
    /// document's buffer through the methods above, so its checks run.
    #[cfg(test)]
    pub(super) fn buffer_mut(&mut self) -> &mut Buffer {
        &mut self.buffer
    }

    /// Gives up the path and the buffer.
    pub(super) fn into_parts(self) -> (Option<Named>, Buffer) {
        (self.file, self.buffer)
    }
}
