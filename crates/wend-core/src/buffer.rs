use std::{
    collections::VecDeque,
    mem, ops,
    sync::atomic::{AtomicU64, Ordering},
};

use crop::{Rope, RopeBuilder};
use wend_term::number;

mod change;
pub use change::{Change, Changes};
pub(crate) use change::{Located, Point};
mod error;
pub use error::{Error, Result};
#[cfg(test)]
mod fuzz;

/// What happened to a buffer's text since changes were last drained.
#[derive(Debug, Clone)]
enum PendingChanges {
    /// The text changed in a way no edit list says (or was never drained yet).
    Replaced,
    /// The edits since the last drain; the vector is drained in place to reuse its capacity.
    Edits(Vec<Change>),
}

/// The id of the next buffer that is made.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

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
/// holds exactly its clean text. The version only goes up, and goes up with every change of the
/// text, which the fuzz test checks, since a check of the state alone can't see a change.
/// `check_invariants` checks the rest.
///
/// It knows nothing of what the text is, a language or a syntax: whoever holds one next to it
/// follows the edits it lists (`located_since`) and its version. Versions count from 0 in every
/// buffer, so what follows a buffer also keeps its `id`, which tells it when it was given another.
#[derive(Debug, Clone)]
pub struct Buffer {
    /// Tells this buffer from every other that was made, see `id`.
    id: u64,
    rope: Rope,
    clean_rope: Rope,
    is_dirty: bool,
    /// Goes up with every change of the text, see `version`.
    version: u64,
    /// The edits since `take_changes` or `drain_changes`, or `Replaced` until the first drain.
    pending: PendingChanges,
    /// The last edits with where they were, the one that made version `located_base + 1` first,
    /// for whatever follows the text edit by edit, see `located_since`.
    located: VecDeque<Located>,
    /// The version the text had before the first of `located`.
    located_base: u64,
}

impl Buffer {
    #[must_use]
    pub fn new() -> Self {
        Self::from_rope(Rope::new())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let content = Self::content(bytes)?;
        let mut rope_builder = RopeBuilder::new();
        rope_builder.append(content);
        Ok(Self::from_rope(rope_builder.build()))
    }

    /// Takes in the file's new contents as the clean state. Without unsaved edits the text
    /// becomes them too, with unsaved edits it stays as it is. Contents that are the clean text
    /// already change nothing, so the version stays.
    pub fn update(&mut self, bytes: &[u8]) -> Result<()> {
        let content = Self::content(bytes)?;
        if self.clean_rope == content {
            return Ok(());
        }
        let mut rope_builder = RopeBuilder::new();
        rope_builder.append(content);
        self.clean_rope = rope_builder.build();
        if !self.is_dirty {
            self.rope = self.clean_rope.clone();
            self.version += 1;
            self.replaced();
            self.forget_located();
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
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            clean_rope: rope.clone(),
            rope,
            is_dirty: false,
            version: 0,
            pending: PendingChanges::Replaced,
            located: VecDeque::new(),
            located_base: 0,
        };
        buffer.check_invariants();
        buffer
    }

    #[must_use]
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// A number that no other buffer made in this run has, and that this one keeps through every
    /// change of its text: an edit, a revert and an update. What follows a buffer by its
    /// `version` keeps it, since the versions of two buffers say nothing of each other. A clone
    /// has the id of the buffer it was made from, which it is a copy of until either is changed.
    #[must_use]
    pub(crate) fn id(&self) -> u64 {
        self.id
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

    /// Keeps `located`, the edit that made the version there is now, for `located_since`. The
    /// oldest is let go of when there are too many, so a buffer nobody follows holds a few.
    fn record_located(&mut self, located: &Located) {
        if self.located.len() == MAX_LOCATED {
            self.located.pop_front();
            self.located_base += 1;
        }
        self.located.push_back(*located);
    }

    /// Lets go of every edit there is, since the text changed in a way none of them says.
    fn forget_located(&mut self) {
        self.located.clear();
        self.located_base = self.version;
    }

    /// The edits that made the text what it is from what it was at `version`, in the order they
    /// were made, each with where it was. None when the text was replaced since, or when it is
    /// too long ago for the edits to be kept: what follows the text starts again from the whole of
    /// it. A version from a text that never was this one gives none too.
    ///
    /// This is a second list of the edits next to `take_changes`, since a follower of the text,
    /// such as a parser, asks for its own and doesn't take them from the other asker.
    #[must_use]
    pub(crate) fn located_since(&self, version: u64) -> Option<impl Iterator<Item = &Located>> {
        let skip = usize::try_from(version.checked_sub(self.located_base)?).ok()?;
        (skip <= self.located.len()).then(|| self.located.iter().skip(skip))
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
        let located = Located::new(&self.rope, &range, text);
        self.rope.replace(range, text);
        self.is_dirty = true;
        self.version += 1;
        self.record_located(&located);
        self.record(change);
        self.check_invariants();
        change
    }

    /// Throws away every edit since the last load or save. Edits that left the clean text as it
    /// was, such as a letter typed and deleted again, leave the text and the version as they are.
    pub fn revert(&mut self) {
        // Nothing to undo, so the text stays and so does the version
        if !self.is_dirty {
            return;
        }
        if self.rope == self.clean_rope {
            self.is_dirty = false;
            self.check_invariants();
            return;
        }
        // Copy, not swap, a swap would make the edits the new clean state
        self.rope = self.clean_rope.clone();
        self.is_dirty = false;
        self.version += 1;
        self.replaced();
        self.forget_located();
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
        assert!(
            self.located.len() <= MAX_LOCATED
                && self.located_base + number::exact::<usize, u64>(self.located.len())
                    == self.version,
            "record_located keeps one edit for each of the last versions, and forget_located \
             starts again at the version of a text that was replaced"
        );
    }
}

/// How many edits a buffer lists for `take_changes` before it only says the text was replaced,
/// so a buffer nobody asks about doesn't keep a list that only grows.
const MAX_CHANGES: usize = 256;

/// How many edits a buffer keeps with where they were, for what follows the text edit by edit to
/// catch up from. One that is further behind starts from the whole text again.
const MAX_LOCATED: usize = 1024;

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
    fn every_buffer_has_an_id_of_its_own_and_a_clone_has_that_of_its_original() {
        let (first, second) = (Buffer::from("same"), Buffer::from("same"));
        assert_eq!(
            (first.version(), second.version()),
            (0, 0),
            "the versions say nothing of which buffer it is"
        );
        assert_ne!(first.id(), second.id());
        assert_ne!(Buffer::new().id(), Buffer::from_bytes(b"").unwrap().id());

        let mut edited = first.clone();
        edited.edit(0..0, "x");
        edited.revert();
        assert_eq!(edited.id(), first.id(), "a copy, and edits keep the buffer");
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
    fn an_update_with_the_text_the_buffer_has_changes_nothing() {
        let text = "fn a() {}";
        let mut buffer = Buffer::from(text);
        let mut out = Vec::new();
        buffer.drain_changes(&mut out);
        let before = buffer.version();

        buffer.update(text.as_bytes()).unwrap();

        assert_eq!(buffer.version(), before);
        assert_eq!(
            buffer.drain_changes(&mut out),
            Some(&[][..]),
            "nothing happened to the text"
        );
        assert_eq!(
            buffer.located_since(before).unwrap().count(),
            0,
            "and no edit is listed for what follows the text"
        );

        buffer.edit(0..0, "x");
        buffer.update(text.as_bytes()).unwrap();
        assert_eq!(
            buffer.rope().to_string(),
            format!("x{text}"),
            "the unsaved edit is still there"
        );
    }

    #[test]
    fn a_revert_of_edits_that_cancel_out_changes_nothing_but_the_dirty_flag() {
        let text = "fn a() {}";
        let mut buffer = Buffer::from(text);
        buffer.edit(0..0, "x");
        buffer.edit(0..1, "");
        assert!(buffer.is_dirty(), "an edit was made, whatever it left");
        let before = buffer.version();

        buffer.revert();

        assert!(!buffer.is_dirty());
        assert_eq!(buffer.version(), before);
        assert_eq!(buffer.rope().to_string(), text);
        assert_eq!(
            buffer.located_since(before - 2).unwrap().count(),
            2,
            "the two edits are still listed for what follows the text, which they brought back"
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

    #[test]
    fn the_edits_since_a_version_come_in_the_order_they_were_made_with_where_they_were() {
        let mut buffer = Buffer::from("ab\ncd");
        let first = buffer.version();
        buffer.edit(1..2, "XY\nZ");
        let second = buffer.version();
        buffer.edit(0..0, "!");

        let since_first: Vec<_> = buffer.located_since(first).unwrap().collect();
        let since_second: Vec<_> = buffer.located_since(second).unwrap().collect();

        assert_eq!(since_first.len(), 2);
        assert_eq!(since_first[0].change(), Change::new(1, 1, 4));
        assert_eq!(since_first[0].start(), Point { row: 0, column: 1 });
        assert_eq!(since_first[0].new_end(), Point { row: 1, column: 1 });
        assert_eq!(since_first[1].change(), Change::new(0, 0, 1));
        assert_eq!(since_second.len(), 1, "only the edits after it");
        assert_eq!(since_second[0], since_first[1]);
        assert_eq!(
            buffer.located_since(buffer.version()).unwrap().count(),
            0,
            "nothing happened since the text is what it is"
        );
    }

    #[test]
    fn a_text_that_was_replaced_gives_no_edits_from_before() {
        let mut buffer = Buffer::from_bytes(b"abc").unwrap();
        buffer.edit(3..3, "d");
        let before = buffer.version();

        buffer.revert();
        assert!(
            buffer.located_since(before).is_none(),
            "a revert is no edit"
        );
        let after_revert = buffer.version();
        assert_eq!(buffer.located_since(after_revert).unwrap().count(), 0);
        buffer.edit(0..0, "x");
        buffer.revert();
        buffer.update(b"new").unwrap();
        assert!(
            buffer.located_since(after_revert).is_none(),
            "nor is an update that replaces the text"
        );
    }

    #[test]
    fn a_follower_that_is_too_far_behind_starts_again_and_a_version_that_is_not_ours_gives_none() {
        let mut buffer = Buffer::new();
        let start = buffer.version();
        for _ in 0..=MAX_LOCATED {
            buffer.edit(0..0, "x");
        }

        assert!(
            buffer.located_since(start).is_none(),
            "the oldest edit was let go of"
        );
        let kept = buffer.version() - u64::try_from(MAX_LOCATED).unwrap();
        assert_eq!(buffer.located_since(kept).unwrap().count(), MAX_LOCATED);
        assert!(
            buffer.located_since(buffer.version() + 1).is_none(),
            "a version ahead of the text is of another text"
        );
    }
}
