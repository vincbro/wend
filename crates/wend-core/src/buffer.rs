use std::{mem, ops, sync::Arc};

use crop::{Rope, RopeBuilder};

mod change;
pub use change::{Change, Changes};
mod error;
pub use error::{Error, Result};
#[cfg(test)]
mod fuzz;

use crate::syntax::{Grammar, Highlight, LanguageTag, Loader, Syntax};

/// What happened to a buffer's text since changes were last drained.
#[derive(Debug, Clone)]
enum PendingChanges {
    /// The text changed in a way no edit list says (or was never drained yet).
    Replaced,
    /// The edits since the last drain; the vector is drained in place to reuse its capacity.
    Edits(Vec<Change>),
}

/// What a file that changed on disk means for the buffer of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reload {
    /// The disk holds the clean text already, as after the buffer's own save.
    Same,
    /// The buffer has no unsaved edits, so `update` replaces its text.
    Replaced,
    /// The buffer has unsaved edits, and `update` would leave them standing on a clean text
    /// they weren't made against.
    Kept,
}

/// Holds a text, plus its clean state. Where it came from is not its business, a document
/// pairs it with a path.
///
/// There is no undo history. `clean_rope` is the text as it was last loaded or saved, and
/// undoing reverts to it. crop shares tree nodes between clones, so keeping it around only
/// costs the parts that differ.
///
/// After every public call the text is no longer than `MAX_LEN`, a buffer that isn't dirty
/// holds exactly its clean text, and the syntax, when there is one, is of the grammar of the
/// buffer's language. The version only goes up, and goes up with every change of the text, which
/// the fuzz test checks, since a check of the state alone can't see a change. `check_invariants`
/// checks the rest.
#[derive(Debug, Clone)]
pub struct Buffer {
    rope: Rope,
    clean_rope: Rope,
    is_dirty: bool,
    /// Goes up with every change of the text, see `version`.
    version: u64,
    /// The edits since `take_changes` or `drain_changes`, or `Replaced` until the first drain.
    pending: PendingChanges,
    /// The language the text is written in, whether or not its grammar is loaded yet.
    language: Option<LanguageTag>,
    /// None for plain text, and until the grammar of `language` is attached.
    syntax: Option<Syntax>,
}

impl Buffer {
    #[must_use]
    pub fn new() -> Self {
        Self::from_rope(Rope::new())
    }

    /// The language the text is written in, whether or not its grammar is loaded yet.
    #[must_use]
    pub fn language(&self) -> Option<&LanguageTag> {
        self.language.as_ref()
    }

    /// Sets the language the text is written in. A different language drops the syntax, which
    /// came from the old grammar, until the grammar of the new one is attached.
    pub fn set_language(&mut self, language: Option<LanguageTag>) {
        if language != self.language {
            self.syntax = None;
        }
        self.language = language;
        self.check_invariants();
    }

    /// Gives the buffer `grammar` to parse and highlight with, if it is the grammar of the
    /// buffer's language. Anything else, and the grammar the buffer already has, changes
    /// nothing.
    pub(crate) fn attach(&mut self, grammar: &Arc<Grammar>) {
        if self.language.as_ref() != Some(grammar.tag()) {
            return;
        }
        if self
            .syntax
            .as_ref()
            .is_some_and(|syntax| syntax.is_of(grammar))
        {
            return;
        }
        self.syntax = Some(Syntax::new(Arc::clone(grammar)));
        self.check_invariants();
    }

    /// The names of the languages the text uses that nothing has said what they mean yet, such as
    /// the `rust` of a fenced block of Markdown. See `Syntax::waiting_injections`.
    pub(crate) fn waiting_injections(&self) -> impl Iterator<Item = &str> {
        self.syntax.iter().flat_map(Syntax::waiting_injections)
    }

    /// Says which grammar the language `name` that the text uses is written with, none when no
    /// language has that name. See `Syntax::resolve_injection`.
    pub(crate) fn resolve_injection(&mut self, name: &str, grammar: Option<&Arc<Grammar>>) {
        if let Some(syntax) = &mut self.syntax {
            syntax.resolve_injection(name, grammar);
        }
        self.check_invariants();
    }

    /// The highlighted stretches of the text that touch `bytes`, see `Syntax::highlights`.
    /// There are none for plain text, or before the first parse.
    pub(crate) fn highlights(
        &mut self,
        bytes: ops::Range<usize>,
    ) -> impl Iterator<Item = (ops::Range<usize>, Highlight)> + '_ {
        let rope = &self.rope;
        self.syntax
            .as_mut()
            .map(|syntax| syntax.highlights(rope, bytes))
            .into_iter()
            .flatten()
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let content = Self::content(bytes)?;
        let mut rope_builder = RopeBuilder::new();
        rope_builder.append(content);
        Ok(Self::from_rope(rope_builder.build()))
    }

    /// Takes in the file's new contents as the clean state. Without unsaved edits the text
    /// becomes them too, with unsaved edits it stays as it is.
    pub fn update(&mut self, bytes: &[u8]) -> Result<()> {
        let content = Self::content(bytes)?;
        let mut rope_builder = RopeBuilder::new();
        rope_builder.append(content);
        self.clean_rope = rope_builder.build();
        if !self.is_dirty {
            self.rope = self.clean_rope.clone();
            self.version += 1;
            self.replaced();
            // The whole text is new, there is no edit for the tree to follow
            if let Some(syntax) = &mut self.syntax {
                syntax.reset();
            }
        }
        self.check_invariants();
        Ok(())
    }

    /// Says what `bytes`, the file as it is on disk now, would mean for this buffer. Nothing
    /// changes, so a buffer with unsaved edits can be left alone.
    pub(crate) fn reload_of(&self, bytes: &[u8]) -> Result<Reload> {
        let content = Self::content(bytes)?;
        Ok(if self.clean_rope == content {
            Reload::Same
        } else if self.is_dirty {
            Reload::Kept
        } else {
            Reload::Replaced
        })
    }

    /// Returns `bytes` as text, or says why it can't be: too long for the wrap's `u32`
    /// offsets, or not UTF-8.
    fn content(bytes: &[u8]) -> Result<&str> {
        check_len(bytes.len())?;
        str::from_utf8(bytes).map_err(|_| Error::InvalidUtf8)
    }

    fn from_rope(rope: Rope) -> Self {
        let buffer = Self {
            clean_rope: rope.clone(),
            rope,
            is_dirty: false,
            version: 0,
            pending: PendingChanges::Replaced,
            language: None,
            syntax: None,
        };
        buffer.check_invariants();
        buffer
    }

    #[must_use]
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// A number that goes up with every change of the text: an edit, a revert of edits and an
    /// update that replaces it. It never goes down, an undo included, since a language server
    /// needs it to rise whichever way the text moved. A save leaves the text as it is, so it
    /// leaves the version too. It counts changes in this buffer and means nothing to another.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Says what happened to the text since this was last called, or since the buffer was made,
    /// and starts again from here.
    pub fn take_changes(&mut self) -> Changes {
        let changes = match &mut self.pending {
            PendingChanges::Replaced => {
                self.pending = PendingChanges::Edits(Vec::new());
                Changes::Replaced
            }
            PendingChanges::Edits(edits) => {
                // The caller takes the list, so no memory of it is kept here
                Changes::Edits(mem::take(edits).into_boxed_slice())
            }
        };
        self.check_invariants();
        changes
    }

    /// Replaces the contents of `out` with what happened to the text since this (or
    /// `take_changes`) was last called, reusing both `self`'s and `out`'s allocations. Returns
    /// `Some(&[Change])` for edits, or `None` when the text was replaced.
    pub(crate) fn drain_changes<'a>(&mut self, out: &'a mut Vec<Change>) -> Option<&'a [Change]> {
        out.clear();
        let edits = match &mut self.pending {
            PendingChanges::Replaced => {
                self.pending = PendingChanges::Edits(Vec::new());
                None
            }
            PendingChanges::Edits(edits) => {
                out.append(edits);
                Some(out.as_slice())
            }
        };
        self.check_invariants();
        edits
    }

    /// Notes `change` for `take_changes`, or gives up listing them when there are too many to be
    /// worth sending.
    fn record(&mut self, change: Change) {
        let PendingChanges::Edits(edits) = &mut self.pending else {
            return;
        };
        if edits.len() >= MAX_CHANGES {
            self.replaced();
            return;
        }
        edits.push(change);
    }

    /// Notes that the text changed in a way no list of edits says.
    fn replaced(&mut self) {
        self.pending = PendingChanges::Replaced;
    }

    /// Returns whether the text differs from the last load or save.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.is_dirty
    }

    /// Replaces `range` with `text`, the only way the text changes.
    ///
    /// # Panics
    ///
    /// If `range` is out of bounds or doesn't fall on char boundaries, or if the text would
    /// get longer than `MAX_LEN`.
    pub fn edit(&mut self, range: ops::Range<usize>, text: &str) -> Change {
        assert!(
            range.start <= range.end && range.end <= self.rope.byte_len(),
            "edit ranges come from selections, which stay inside the rope, got {range:?}"
        );
        assert!(
            self.rope.is_char_boundary(range.start) && self.rope.is_char_boundary(range.end),
            "edit ranges come from selections, which sit on grapheme starts, got {range:?}"
        );

        assert!(
            self.rope.byte_len() - range.len() + text.len() <= MAX_LEN,
            "edits insert what a key or a paste holds, which can't outgrow the wrap's u32 offsets"
        );

        let change = Change::new(range.start, range.len(), text.len());
        if range.is_empty() && text.is_empty() {
            return change;
        }

        // Before the replace, the old end of the range only exists in the old text
        if let Some(syntax) = &mut self.syntax {
            syntax.edit(&self.rope, &range, text);
        }
        self.rope.replace(range, text);
        self.is_dirty = true;
        self.version += 1;
        self.record(change);
        self.check_invariants();
        change
    }

    /// Throws away every edit since the last load or save.
    pub fn revert(&mut self) {
        // Nothing to undo, so the text stays and so does the version
        if !self.is_dirty {
            return;
        }
        // Copy, not swap, a swap would make the edits the new clean state
        self.rope = self.clean_rope.clone();
        self.is_dirty = false;
        self.version += 1;
        self.replaced();
        // The edits being undone weren't recorded, so the tree can't follow them back
        if let Some(syntax) = &mut self.syntax {
            syntax.reset();
        }
        self.check_invariants();
    }

    /// Takes `rope` for what is now saved, which is how a save ends once it is written.
    /// The buffer is clean only if that is its text, which comparing them costs as much as they
    /// are long.
    pub(crate) fn saved(&mut self, rope: Rope) {
        self.is_dirty = self.rope != rope;
        self.clean_rope = rope;
        self.check_invariants();
    }

    /// Brings the tree up to date with the text. Does nothing for plain text, or when the tree
    /// already is.
    pub(crate) fn reparse(&mut self, loader: &mut Loader) -> Result<()> {
        let result = match &mut self.syntax {
            Some(syntax) => loader.parse(&self.rope, syntax).map_err(Into::into),
            None => Ok(()),
        };
        self.check_invariants();
        result
    }

    /// Checks the rules every public function has to leave the buffer in. Debug builds only.
    ///
    /// Comparing the texts costs as much as they are long, so it is skipped for the big
    /// ones.
    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        assert!(
            self.rope.byte_len() <= MAX_LEN,
            "check_len and edit keep the text within the wrap's u32 offsets, got {} bytes",
            self.rope.byte_len()
        );
        if !self.is_dirty && self.rope.byte_len() <= MAX_COMPARED_LEN {
            assert!(
                self.rope == self.clean_rope,
                "edit is the only way the text changes and it sets is_dirty, revert, saved and \
                 update bring the two texts together"
            );
        }
        if let PendingChanges::Edits(edits) = &self.pending {
            assert!(
                edits.len() <= MAX_CHANGES,
                "record gives up listing past the most that are listed"
            );
        }
        if let Some(syntax) = &self.syntax {
            syntax.check_invariants();
            assert!(
                self.language.as_ref() == Some(syntax.tag()),
                "set_language drops the syntax of another language and attach only takes the \
                 grammar of the buffer's language"
            );
        }
    }
}

/// How many edits a buffer lists for `take_changes` before it only says the text was replaced,
/// so a buffer nobody asks about doesn't keep a list that only grows.
const MAX_CHANGES: usize = 256;

/// The longest text a buffer takes in. The wrap stores byte offsets as `u32`, with one to
/// spare for the slot after the last byte.
const MAX_LEN: usize = u32::MAX as usize - 1;

/// The longest text `check_invariants` compares with the clean one, which costs as much as
/// the text is long.
const MAX_COMPARED_LEN: usize = 1 << 16;

fn check_len(len: usize) -> Result<()> {
    if len > MAX_LEN {
        return Err(Error::TooLarge);
    }
    Ok(())
}

impl Default for Buffer {
    fn default() -> Self {
        Self::new()
    }
}

impl From<&str> for Buffer {
    fn from(text: &str) -> Self {
        Self::from_rope(Rope::from(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{syntax, test_grammar};

    #[test]
    fn text_the_wrap_cannot_address_is_refused() {
        assert!(
            check_len(MAX_LEN).is_ok(),
            "the longest text is still taken"
        );
        assert!(
            matches!(check_len(MAX_LEN + 1), Err(Error::TooLarge)),
            "one byte more has no u32 offset for the slot after its end"
        );
    }

    #[test]
    fn edit_applies_and_dirties() {
        let mut buffer = Buffer::from("hello world");
        let change = buffer.edit(6..11, "wend");
        assert_eq!(buffer.rope().to_string(), "hello wend", "world is replaced");
        assert_eq!(
            change,
            Change::new(6, 5, 4),
            "the change holds the removed and inserted lengths"
        );
        assert!(buffer.is_dirty(), "an edit dirties the buffer");
    }

    #[test]
    fn empty_edit_stays_clean() {
        let mut buffer = Buffer::from("abc");
        buffer.edit(1..1, "");
        assert!(!buffer.is_dirty(), "nothing was inserted or removed");
    }

    #[test]
    #[should_panic(expected = "grapheme starts")]
    fn edit_inside_a_char_panics() {
        let mut buffer = Buffer::from("é");
        buffer.edit(1..1, "x");
    }

    #[test]
    fn revert_restores_clean() {
        let mut buffer = Buffer::from("abc");
        buffer.edit(0..1, "X");
        buffer.edit(3..3, "Y");
        buffer.revert();
        assert_eq!(buffer.rope().to_string(), "abc");
        assert!(!buffer.is_dirty());
    }

    #[test]
    fn the_version_goes_up_with_each_way_the_text_changes() {
        let mut buffer = Buffer::from_bytes(b"abc").unwrap();
        let mut last = buffer.version();
        let mut rose = |buffer: &Buffer, what: &str| {
            assert!(buffer.version() > last, "{what} changes the text");
            last = buffer.version();
        };

        buffer.edit(3..3, "d");
        rose(&buffer, "an edit");
        buffer.revert();
        rose(
            &buffer,
            "a revert of edits, the undo of a server's version too",
        );
        buffer.update(b"xyz").unwrap();
        rose(&buffer, "an update of a text with no edits");
    }

    #[test]
    fn the_version_stays_when_the_text_does() {
        let mut buffer = Buffer::from_bytes(b"abc").unwrap();
        buffer.edit(3..3, "d");
        let version = buffer.version();

        buffer.edit(1..1, "");
        buffer.saved(buffer.rope().clone());
        buffer.revert();
        assert_eq!(
            buffer.version(),
            version,
            "an empty edit, a save and a revert of a clean text leave the text as it is"
        );

        buffer.edit(0..0, "x");
        let version = buffer.version();
        buffer.update(b"new").unwrap();
        assert_eq!(
            buffer.version(),
            version,
            "an update under unsaved edits only changes the clean text"
        );
    }

    #[test]
    fn non_utf8_file_is_an_error() {
        let result = Buffer::from_bytes(b"caf\xe9");
        assert!(
            matches!(result, Err(Error::InvalidUtf8)),
            "a latin-1 file is refused, not a panic"
        );
    }

    #[test]
    fn a_save_is_clean_only_if_the_text_stayed() {
        let mut buffer = Buffer::from("a");
        buffer.edit(1..1, "b");
        let rope = buffer.rope().clone();
        buffer.saved(rope.clone());
        assert!(!buffer.is_dirty(), "the text is what was saved");

        buffer.edit(2..2, "c");
        buffer.saved(rope);
        assert!(buffer.is_dirty(), "typed after the text was taken");
        buffer.revert();
        assert_eq!(buffer.rope().to_string(), "ab");
    }

    #[test]
    fn save_then_revert_keeps_saved_text() {
        let mut buffer = Buffer::from_bytes(b"abc").unwrap();
        buffer.edit(3..3, "d");
        buffer.saved(buffer.rope().clone());
        buffer.edit(0..1, "X");
        buffer.revert();

        assert_eq!(buffer.rope().to_string(), "abcd");
    }

    #[test]
    fn update_without_edits_takes_the_new_text() {
        let mut buffer = Buffer::from_bytes(b"abc").unwrap();
        buffer.update(b"xyz").unwrap();
        assert_eq!(buffer.rope().to_string(), "xyz");
        assert!(!buffer.is_dirty());
    }

    #[test]
    fn update_with_edits_keeps_them() {
        let mut buffer = Buffer::from_bytes(b"abc").unwrap();
        buffer.edit(3..3, "d");
        buffer.update(b"xyz").unwrap();
        assert_eq!(
            buffer.rope().to_string(),
            "abcd",
            "unsaved edits aren't thrown away"
        );

        buffer.revert();
        assert_eq!(
            buffer.rope().to_string(),
            "xyz",
            "the new contents are the clean state"
        );
    }

    #[test]
    fn update_with_invalid_utf8_is_an_error() {
        let mut buffer = Buffer::from_bytes(b"abc").unwrap();
        assert!(matches!(buffer.update(b"caf\xe9"), Err(Error::InvalidUtf8)));
        assert_eq!(buffer.rope().to_string(), "abc", "the text is left alone");
    }

    #[test]
    fn attach_takes_only_the_grammar_of_the_buffers_language() {
        let (_, grammar) = syntax::tests::rust();
        let mut buffer = Buffer::from("fn a() {}");

        buffer.attach(&grammar);
        assert!(
            buffer.syntax.is_none(),
            "a buffer with no language takes none"
        );

        buffer.set_language(Some(LanguageTag::new("python")));
        buffer.attach(&grammar);
        assert!(
            buffer.syntax.is_none(),
            "nor the grammar of another language"
        );

        buffer.set_language(Some(LanguageTag::new("rust")));
        buffer.attach(&grammar);
        assert!(buffer.syntax.is_some(), "its own language's grammar fits");
    }

    #[test]
    fn attaching_the_same_grammar_again_keeps_the_tree() {
        let text = "fn a() {}";
        let (loader, mut buffer) = syntax::tests::rust_buffer(text);
        let grammar = Arc::clone(loader.grammar(&LanguageTag::new("rust")).unwrap());

        buffer.attach(&grammar);

        assert_ne!(
            buffer.highlights(0..text.len()).count(),
            0,
            "the parsed tree is still there"
        );
    }

    #[test]
    fn a_newer_load_of_the_language_replaces_the_syntax() {
        let text = "fn a() {}";
        let (mut loader, mut buffer) = syntax::tests::rust_buffer(text);
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let newer = loader
            .load(LanguageTag::new("rust"), &wasm, &highlights, b"", &[])
            .unwrap();

        buffer.attach(&newer);

        assert_eq!(
            buffer.highlights(0..text.len()).count(),
            0,
            "the old tree came from the old grammar, the new one has to parse"
        );
    }

    #[test]
    fn changing_the_language_drops_the_syntax_and_keeping_it_does_not() {
        let text = "fn a() {}";
        let (_, mut buffer) = syntax::tests::rust_buffer(text);

        buffer.set_language(Some(LanguageTag::new("rust")));
        assert_ne!(
            buffer.highlights(0..text.len()).count(),
            0,
            "the same language keeps its tree"
        );

        buffer.set_language(Some(LanguageTag::new("python")));
        assert_eq!(
            buffer.highlights(0..text.len()).count(),
            0,
            "another language starts without one"
        );
    }

    #[test]
    fn a_revert_and_a_new_file_both_leave_the_tree_to_a_new_parse() {
        let text = "fn a() {}";
        let (mut loader, mut buffer) = syntax::tests::rust_buffer(text);

        buffer.edit(0..0, "x");
        buffer.revert();
        assert_eq!(
            buffer.highlights(0..text.len()).count(),
            0,
            "the undone edits weren't recorded, so the tree can't follow them"
        );
        buffer.reparse(&mut loader).unwrap();
        assert_ne!(buffer.highlights(0..text.len()).count(), 0, "parsed again");

        buffer.update(b"fn b() {}").unwrap();
        assert_eq!(
            buffer.highlights(0..text.len()).count(),
            0,
            "the new text has no edit for the tree to follow either"
        );
    }

    #[test]
    fn drain_changes_reuses_buffers_and_reports_replacements() {
        let mut buffer = Buffer::from("abc");
        let mut out = Vec::new();
        assert_eq!(
            buffer.drain_changes(&mut out),
            None,
            "fresh buffer is replaced"
        );

        let change = buffer.edit(1..2, "xy");
        assert_eq!(buffer.drain_changes(&mut out), Some(&[change][..]));
        assert_eq!(buffer.drain_changes(&mut out), Some(&[][..]));

        let PendingChanges::Edits(edits) = &buffer.pending else {
            panic!("buffer should stay in Edits state after draining");
        };
        assert!(
            edits.capacity() > 0 && out.capacity() > 0,
            "both vectors retain their capacity across drains"
        );
    }
}
