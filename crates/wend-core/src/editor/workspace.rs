use std::{
    collections::{HashMap, HashSet},
    iter,
    num::NonZeroUsize,
    path::Path,
    sync::Arc,
};

use crop::Rope;
use wend_syntax::{Grammar, Highlighter, LanguageTag, Loader, OverlaySource};
use wend_text::buffer::{Buffer, Change, Reload};

use super::{Error, Result};
use crate::{
    FilePath,
    config::{LanguageSettings, Languages},
    diagnostics::Store,
    highlighted::Highlighted,
    input::GrammarFiles,
    output::Output,
    scratch::Scratch,
};

mod document;
use document::Document;
pub(super) use document::Named;

/// How many times text is parsed again after the languages it names are settled, since the text
/// of one language can name another.
const SETTLE_PASSES: usize = 4;

/// The files that are open, and the grammars they are written in.
///
/// `documents` holds every open document except the one the scratch shows, whose file is
/// `shown`, so each open file lives in exactly one place. The buffer shown is the
/// scratch's, so what changes it takes the scratch.
///
/// After every public call every hidden buffer keeps its own invariants, no path is open twice,
/// a language that is being waited for isn't loaded yet, and a grammar the frontend said it has
/// none of isn't waited for. `check_invariants` checks them.
/// What a text box was dressed with, and what its frontend is yet to be asked.
#[derive(Debug, Default)]
pub(super) struct Dressed {
    /// The language of the text, when nobody has asked about it yet.
    pub(super) language: Option<LanguageTag>,
    /// The grammars of the languages its text names, when nobody has asked for them yet.
    pub(super) grammars: Vec<LanguageTag>,
}

#[derive(Debug)]
pub(super) struct Workspace {
    documents: Vec<Document>,
    /// The file the scratch's buffer came from, none for a buffer that never had one.
    shown: Option<Named>,
    loader: Loader,
    /// The languages the frontend was asked about and hasn't answered yet, so a buffer opened
    /// meanwhile doesn't ask again.
    requested_languages: HashSet<LanguageTag>,
    /// What the frontend said of each language it answered for.
    settings: HashMap<LanguageTag, LanguageSettings>,
    /// The grammars the frontend was asked for to parse text inside a file and hasn't answered
    /// yet, so a second name for the same language doesn't ask again.
    requested_grammars: HashSet<LanguageTag>,
    /// The languages the frontend answered for with no grammar, whose names stay plain text.
    unavailable_grammars: HashSet<LanguageTag>,
    /// What each file was last sent as, with `Output::Document`.
    sent: HashMap<FilePath, Sent>,
    /// Reusable buffer for draining edits during `sync` without per-keystroke allocations.
    edits: Vec<Change>,
    /// Reusable buffers for `settle_injections` so frames without injections allocate nothing.
    waiting_names: String,
    waiting_ends: Vec<usize>,
}

/// What a document was when `Output::Document` last told the frontend of it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sent {
    version: u64,
    language: Option<LanguageTag>,
}

/// Notes that the document at `path` is now `now`. Returns whether that is news.
fn note_sent(sent: &mut HashMap<FilePath, Sent>, path: &FilePath, now: &Sent) -> bool {
    if sent.get(path) == Some(now) {
        return false;
    }
    sent.insert(path.clone(), now.clone());
    true
}

impl Workspace {
    pub(super) fn new(loader: Loader) -> Self {
        Self {
            documents: vec![],
            shown: None,
            loader,
            requested_languages: HashSet::new(),
            settings: HashMap::new(),
            requested_grammars: HashSet::new(),
            unavailable_grammars: HashSet::new(),
            sent: HashMap::new(),
            edits: Vec::new(),
            waiting_names: String::new(),
            waiting_ends: Vec::new(),
        }
    }

    /// Shows `file`, which holds `bytes`, in `scratch`, reusing its document if it's among the
    /// open documents. The document shown before joins them.
    pub(super) fn show_file(
        &mut self,
        scratch: &mut Scratch,
        file: Named,
        bytes: &[u8],
    ) -> Result<()> {
        if self.shown_path() == Some(&file.path) {
            scratch.update(bytes)?;
            self.shown = Some(file);
            return Ok(());
        }
        let (buffer, highlighter) = match self.hidden_index(&file.path) {
            Some(index) => {
                // Before it leaves the list, so bytes that can't be taken don't lose the document
                self.documents[index].update(bytes)?;
                let (_, buffer, highlighter) = self.documents.swap_remove(index).into_parts();
                (buffer, highlighter)
            }
            None => (Buffer::from_bytes(bytes)?, Highlighter::new()),
        };
        let (hidden, hidden_highlighter) = scratch.open_buffer(buffer, highlighter);
        let hidden_file = self.shown.replace(file);
        self.documents
            .push(Document::new(hidden_file, hidden, hidden_highlighter));
        Ok(())
    }

    /// Takes in what the file at `path` holds now, which it didn't change by being shown. A
    /// document without unsaved edits follows the disk, and one with them is left as it is.
    /// Returns none for a file that isn't open.
    pub(super) fn changed(
        &mut self,
        scratch: &mut Scratch,
        path: &FilePath,
        bytes: &[u8],
    ) -> Result<Option<Reload>> {
        if self.shown_path() == Some(path) {
            let reload = scratch.buffer().reload_of(bytes)?;
            if reload == Reload::Replaced {
                scratch.update(bytes)?;
            }
            return Ok(Some(reload));
        }
        let Some(index) = self.hidden_index(path) else {
            return Ok(None);
        };
        let document = &mut self.documents[index];
        let reload = document.buffer().reload_of(bytes)?;
        if reload == Reload::Replaced {
            document.update(bytes)?;
        }
        Ok(Some(reload))
    }

    /// Shows `file` when nothing exists at its path on disk. An already-open document at that
    /// path keeps its text (both clean and dirty); a brand-new path opens an empty buffer.
    pub(super) fn show_missing(&mut self, scratch: &mut Scratch, file: Named) {
        if self.shown_path() == Some(&file.path) {
            self.shown = Some(file);
            return;
        }
        let (buffer, highlighter) = match self.hidden_index(&file.path) {
            Some(index) => {
                let (_, buffer, highlighter) = self.documents.swap_remove(index).into_parts();
                (buffer, highlighter)
            }
            None => (Buffer::new(), Highlighter::new()),
        };
        let (hidden, hidden_highlighter) = scratch.open_buffer(buffer, highlighter);
        let hidden_file = self.shown.replace(file);
        self.documents
            .push(Document::new(hidden_file, hidden, hidden_highlighter));
    }

    /// The names of every document with unsaved edits, shown first, then hidden. None stands for
    /// an unnamed buffer.
    pub(super) fn unsaved(&self, scratch: &Scratch) -> Box<[Option<Box<Path>>]> {
        let mut unsaved = Vec::new();
        if scratch.buffer().is_dirty() {
            unsaved.push(self.shown_name().map(Box::from));
        }
        for document in &self.documents {
            if document.buffer().is_dirty() {
                unsaved.push(document.name().map(Box::from));
            }
        }
        unsaved.into()
    }

    /// Where the document of `path` is among the ones that aren't shown.
    fn hidden_index(&self, path: &FilePath) -> Option<usize> {
        self.documents
            .iter()
            .position(|document| document.path() == Some(path))
    }

    /// The buffer of the open document of `path`, none when there is none.
    pub(super) fn buffer_of<'a>(
        &'a self,
        scratch: &'a Scratch,
        path: &FilePath,
    ) -> Option<&'a Buffer> {
        self.pair_of(scratch, path).map(|(buffer, _)| buffer)
    }

    /// The buffer of the open document of `path` and its highlighter, none when there is none.
    pub(super) fn pair_of<'a>(
        &'a self,
        scratch: &'a Scratch,
        path: &FilePath,
    ) -> Option<(&'a Buffer, &'a Highlighter)> {
        if self.shown_path() == Some(path) {
            return Some((scratch.buffer(), scratch.highlighter()));
        }
        let index = self.hidden_index(path)?;
        let document = &self.documents[index];
        Some((document.buffer(), document.highlighter()))
    }

    fn is_open(&self, path: &FilePath) -> bool {
        self.shown_path() == Some(path) || self.hidden_index(path).is_some()
    }

    /// The paths of the open documents that aren't shown, which a save of the shown text to
    /// another path may not write over.
    pub(super) fn hidden_files(&self) -> Box<[FilePath]> {
        self.documents
            .iter()
            .filter_map(|document| document.path().cloned())
            .collect()
    }

    /// Takes in that `rope`, the text the document of `from` had, was written to
    /// `file`. A document with no path is named by it, and the document of that path is clean if
    /// its text stayed. A copy of a named document changes nothing.
    pub(super) fn saved(
        &mut self,
        scratch: &mut Scratch,
        file: Named,
        from: Option<&FilePath>,
        rope: Rope,
    ) {
        if from.is_some_and(|from| *from != file.path) {
            return;
        }
        if from.is_none() && self.is_open(&file.path) {
            return;
        }
        if self.shown_path() == from {
            self.shown = Some(file);
            scratch.saved(rope);
            return;
        }
        let Some(document) = self
            .documents
            .iter_mut()
            .find(|document| document.path() == from)
        else {
            return;
        };
        document.set_file(file);
        document.saved(rope);
    }

    /// Moves the document of `from`, if there is one, to `to`. The old path is closed if it was
    /// sent, so the new one is told of as a document of its own.
    pub(super) fn rename(
        &mut self,
        from: &FilePath,
        to: FilePath,
        outputs: &mut Vec<Output>,
    ) -> Result<()> {
        if !self.is_open(from) || *from == to {
            return Ok(());
        }
        if self.is_open(&to) {
            return Err(Error::PathOpen(to.as_path().into()));
        }
        let file = Named {
            name: to.as_path().into(),
            path: to,
        };
        if self.sent.remove(from).is_some() {
            outputs.push(Output::Close { path: from.clone() });
        }
        match self.hidden_index(from) {
            Some(index) => self.documents[index].set_file(file),
            None => self.shown = Some(file),
        }
        Ok(())
    }

    /// Puts an `Output::Document` in `outputs` for every document with a path that changed, in
    /// its text or its language, since the frontend was last told of it, the shown one and the
    /// ones that aren't. A document is told of once for each change, and the first time for
    /// every one. The `diagnostics` of a document that changed follow it here, since a buffer
    /// gives its changes once.
    pub(super) fn sync(
        &mut self,
        scratch: &mut Scratch,
        diagnostics: &mut Store,
        outputs: &mut Vec<Output>,
    ) {
        if let Some(file) = &self.shown {
            let buffer = scratch.buffer();
            let now = Sent {
                version: buffer.version(),
                language: scratch.language().cloned(),
            };
            if note_sent(&mut self.sent, &file.path, &now) {
                let rope = buffer.rope().clone();
                let edits = scratch.drain_changes(&mut self.edits);
                diagnostics.follow_edits(&file.path, &rope, edits);
                outputs.push(Output::Document {
                    path: file.path.clone(),
                    language: now.language,
                    version: now.version,
                    rope,
                });
            }
        }
        for document in &mut self.documents {
            let Some(path) = document.path().cloned() else {
                continue;
            };
            let now = Sent {
                version: document.buffer().version(),
                language: document.language().cloned(),
            };
            if !note_sent(&mut self.sent, &path, &now) {
                continue;
            }
            let rope = document.buffer().rope().clone();
            let edits = document.drain_changes(&mut self.edits);
            diagnostics.follow_edits(&path, &rope, edits);
            outputs.push(Output::Document {
                path,
                language: now.language,
                version: now.version,
                rope,
            });
        }
    }

    /// Forgets that the grammar of `tag` was asked for, since it isn't coming and a buffer
    /// opened later may ask again.
    pub(super) fn language_failed(&mut self, tag: &LanguageTag) {
        self.requested_languages.remove(tag);
    }

    /// Reparses the shown buffer if its text changed, and settles the languages its text names,
    /// such as the `rust` of a fenced block. A name that is a language with a grammar is parsed
    /// at once, and one whose grammar the frontend has to give is returned, once, to be asked
    /// for. A buffer whose parse fails goes back to plain text, so one bad grammar doesn't stop
    /// the editor.
    pub(super) fn reparse(
        &mut self,
        scratch: &mut Scratch,
        languages: &Languages,
    ) -> Result<Vec<LanguageTag>> {
        let mut wanted = vec![];
        // The text of a language can name another, so what is settled is parsed and looked at
        // again, but not forever
        for _ in 0..SETTLE_PASSES {
            self.parse_shown(scratch)?;
            if !self.settle_injections(&mut scratch.highlighted(), languages, &mut wanted) {
                return Ok(wanted);
            }
        }
        // What the last pass settled is still to parse
        self.parse_shown(scratch)?;
        Ok(wanted)
    }

    /// Brings the syntax of the shown buffer up to date with its text, and puts the buffer back
    /// to plain text if that fails.
    fn parse_shown(&mut self, scratch: &mut Scratch) -> Result<()> {
        scratch
            .reparse(&mut self.loader)
            .inspect_err(|_| {
                scratch.set_language(None);
            })
            .map_err(Into::into)
    }

    /// Says what each language that the shown text names and nothing has told about means, and
    /// adds to `wanted` the grammars to ask the frontend for. Returns whether it told any, which
    /// leaves the text to be parsed again.
    fn settle_injections(
        &mut self,
        shown: &mut Highlighted<'_>,
        languages: &Languages,
        wanted: &mut Vec<LanguageTag>,
    ) -> bool {
        self.waiting_names.clear();
        self.waiting_ends.clear();
        for name in shown.waiting_injections() {
            self.waiting_names.push_str(name);
            self.waiting_ends.push(self.waiting_names.len());
        }
        if self.waiting_ends.is_empty() {
            return false;
        }
        let mut settled = false;
        let mut start = 0;
        for &end in &self.waiting_ends {
            let name = &self.waiting_names[start..end];
            start = end;
            let tag = languages
                .by_name(name)
                .filter(|tag| !self.unavailable_grammars.contains(tag));
            let Some(tag) = tag else {
                shown.resolve_injection(name, None);
                settled = true;
                continue;
            };
            if let Some(grammar) = self.loader.grammar(tag) {
                shown.resolve_injection(name, Some(grammar));
                settled = true;
            } else if self.requested_grammars.insert(tag.clone()) {
                wanted.push(tag.clone());
            }
        }
        settled
    }

    /// Takes in the grammar of `tag` that the frontend answered for, which text in another file
    /// is written in. None or a grammar that fails to load leaves the names of the language as
    /// plain text.
    pub(super) fn load_grammar(
        &mut self,
        tag: LanguageTag,
        grammar: Option<GrammarFiles>,
    ) -> Result<()> {
        self.requested_grammars.remove(&tag);
        let Some(files) = grammar else {
            self.unavailable_grammars.insert(tag);
            return Ok(());
        };
        let result = self.load(tag.clone(), &files).map(drop);
        if result.is_err() {
            self.unavailable_grammars.insert(tag);
        }
        result
    }

    /// Sets the language of the shown buffer, and gives it the grammar and the widths of the
    /// language if the frontend answered for it. If it didn't, returns the language to ask the
    /// frontend about, once, and the buffer stays plain text, at the default widths, until then.
    #[must_use]
    pub(super) fn set_language(
        &mut self,
        scratch: &mut Scratch,
        language: Option<LanguageTag>,
    ) -> Option<LanguageTag> {
        scratch.set_language(language.clone());
        let asked = match language {
            Some(tag) if self.settings.contains_key(&tag) => {
                if let Some(grammar) = self.loader.grammar(&tag) {
                    scratch.attach(grammar);
                }
                None
            }
            Some(tag) => self.requested_languages.insert(tag.clone()).then_some(tag),
            None => None,
        };
        self.apply_settings(scratch);
        asked
    }

    /// Gives `shown`, a text box that shows a file outside the scratch, the highlights and the tab
    /// width of `language`, and `tab_width` while the language has none. The languages its text
    /// names, such as a fenced block of Markdown, get theirs as far as they are known. What the
    /// frontend was never asked about is returned, once, to be asked. A text that fails to parse
    /// goes back to plain text.
    pub(super) fn dress(
        &mut self,
        mut shown: Highlighted<'_>,
        language: Option<LanguageTag>,
        tab_width: NonZeroUsize,
        languages: &Languages,
    ) -> Result<Dressed> {
        let mut dressed = Dressed::default();
        shown.set_language(language.clone());
        let settings = language.as_ref().and_then(|tag| self.settings.get(tag));
        let of_language = settings.and_then(|settings| settings.tab_width);
        shown.set_tab_width(of_language.unwrap_or(tab_width));
        let Some(tag) = language else {
            return Ok(dressed);
        };
        if !self.settings.contains_key(&tag) {
            dressed.language = self.requested_languages.insert(tag.clone()).then_some(tag);
            return Ok(dressed);
        }
        let Some(grammar) = self.loader.grammar(&tag) else {
            return Ok(dressed);
        };
        shown.attach(grammar);
        // The text of a language can name another, so what is settled is parsed and looked at
        // again, but not forever
        for _ in 0..SETTLE_PASSES {
            shown
                .reparse(&mut self.loader)
                .inspect_err(|_| shown.set_language(None))?;
            if !self.settle_injections(&mut shown, languages, &mut dressed.grammars) {
                return Ok(dressed);
            }
        }
        shown
            .reparse(&mut self.loader)
            .inspect_err(|_| shown.set_language(None))?;
        Ok(dressed)
    }

    /// Records what the frontend said of the language `tag`, gives the grammar to every buffer
    /// written in it, and its widths to the shown buffer. A grammar that fails to load leaves
    /// those buffers as plain text, and the widths are kept all the same.
    pub(super) fn load_language(
        &mut self,
        scratch: &mut Scratch,
        tag: LanguageTag,
        grammar: Option<GrammarFiles>,
        settings: LanguageSettings,
    ) -> Result<()> {
        self.requested_languages.remove(&tag);
        self.requested_grammars.remove(&tag);
        self.settings.insert(tag.clone(), settings);
        self.apply_settings(scratch);
        let Some(files) = grammar else {
            self.unavailable_grammars.insert(tag);
            return Ok(());
        };
        let grammar = match self.load(tag.clone(), &files) {
            Ok(grammar) => grammar,
            Err(error) => {
                self.unavailable_grammars.insert(tag);
                return Err(error);
            }
        };
        scratch.attach(&grammar);
        for document in &mut self.documents {
            document.attach(&grammar);
        }
        Ok(())
    }

    /// Loads the grammar of `tag` with its overlays from `files`.
    fn load(&mut self, tag: LanguageTag, files: &GrammarFiles) -> Result<Arc<Grammar>> {
        let overlays: Vec<_> = files
            .overlays
            .iter()
            .map(|overlay| OverlaySource {
                tag: overlay.tag.clone(),
                wasm: &overlay.wasm,
                highlights: &overlay.highlights,
                on: &overlay.on,
            })
            .collect();
        Ok(self.loader.load(
            tag,
            &files.wasm,
            &files.highlights,
            &files.injections,
            &overlays,
        )?)
    }

    /// The file the scratch shows, none for a buffer that never had one.
    pub(super) fn shown_path(&self) -> Option<&FilePath> {
        self.shown.as_ref().map(|file| &file.path)
    }

    /// The name the user is shown for the file the scratch shows, if it has one.
    pub(super) fn shown_name(&self) -> Option<&Path> {
        self.shown.as_ref().map(|file| &*file.name)
    }

    /// Forgets what the frontend said of every language, since it came from a config that is
    /// gone. The shown buffer is asked about again by whoever calls this.
    pub(super) fn forget_languages(&mut self) {
        self.settings.clear();
        self.requested_languages.clear();
        self.requested_grammars.clear();
        self.unavailable_grammars.clear();
    }

    /// Fits the scratch to the widths of the language of the shown buffer, the default ones when
    /// it has none or the frontend hasn't answered for it.
    pub(super) fn apply_settings(&self, scratch: &mut Scratch) {
        let settings = scratch
            .language()
            .and_then(|tag| self.settings.get(tag))
            .copied()
            .unwrap_or_default();
        scratch.set_layout(settings.max_width, settings.tab_width);
    }
}

impl Workspace {
    /// Checks the rules of what the workspace holds. Debug builds only.
    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        for document in &self.documents {
            document.buffer().check_invariants();
            document.highlighter().check_follows(document.buffer());
        }
        let paths: Vec<_> = iter::once(self.shown_path())
            .chain(self.documents.iter().map(Document::path))
            .flatten()
            .collect();
        for (index, path) in paths.iter().enumerate() {
            assert!(
                !paths[..index].contains(path),
                "show_file reuses the buffer of a file that is open, so {} is in one place",
                path.as_path().display()
            );
        }

        assert!(
            self.sent.keys().all(|path| paths.contains(&path)),
            "a document is only sent while it is open, and rename closes the one it moves"
        );
        assert!(
            self.requested_languages
                .iter()
                .all(|tag| !self.settings.contains_key(tag)),
            "a language is only asked about while the frontend hasn't answered, and \
             load_language stops waiting for it"
        );
        assert!(
            self.requested_grammars
                .is_disjoint(&self.unavailable_grammars),
            "a grammar is asked for only until the frontend answers, and loading moves it from \
             the asked-for to the unavailable when the answer is none or fails to load"
        );
    }
}

/// What the tests of the editor read of the documents, which the workspace keeps.
#[cfg(test)]
pub(super) mod testing;

#[cfg(test)]
mod tests {
    use wend_syntax::testing::grammar;
    use wend_term::{
        canvas::Canvas,
        frame::{Area, CellPosition, Frame, Rect},
        theme::Tag,
    };

    use super::*;
    use crate::{config::Config, probe};

    #[test]
    fn a_loaded_grammar_reaches_the_buffers_that_are_not_shown() {
        let mut scratch =
            Scratch::new(Rect::new(0, 0, Area::new(80, 24)), &Config::default()).unwrap();
        let (wasm, highlights) =
            grammar::rust_grammar().expect("the grammar of the tests is built");
        let mut workspace = Workspace::new(Loader::new().unwrap());
        let text = "fn a() {}";
        let mut highlighter = Highlighter::new();
        highlighter.set_language(Some(LanguageTag::new("rust")));
        workspace
            .documents
            .push(Document::new(None, Buffer::from(text), highlighter));

        workspace
            .load_language(
                &mut scratch,
                LanguageTag::new("rust"),
                Some(GrammarFiles {
                    wasm: wasm.into(),
                    highlights: highlights.into(),
                    injections: Box::default(),
                    overlays: Box::default(),
                }),
                LanguageSettings::default(),
            )
            .unwrap();
        // Shown, as it is when the user goes to it, it is parsed and drawn in the colors of
        // its grammar
        let (_, buffer, highlighter) = workspace.documents.swap_remove(0).into_parts();
        scratch.open_buffer(buffer, highlighter);
        scratch.reparse(&mut workspace.loader).unwrap();
        let mut frame = Frame::new(Area::new(80, 24), None);
        let theme = probe::theme();
        scratch.render(&mut Canvas::root(&mut frame, &theme));

        assert!(
            (0..80)
                .any(|col| probe::is_content(frame.get(CellPosition::new(col, 0)), Tag::Keyword)),
            "the buffer got the grammar while it was out of sight, and its fn is a keyword"
        );
    }
}
