use std::{
    collections::{HashMap, HashSet},
    iter,
    path::Path,
    sync::Arc,
};

use crop::Rope;

use super::{Error, Result};
use crate::{
    FilePath,
    buffer::{Buffer, Changes},
    config::{LanguageSettings, Languages},
    diagnostics::Store,
    input::GrammarFiles,
    output::Output,
    scratch::Scratch,
    syntax::{self, Grammar, LanguageTag, Loader, OverlaySource},
    text_box,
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
}

/// What a document was when `Output::Document` last told the frontend of it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sent {
    version: u64,
    language: Option<LanguageTag>,
}

/// Notes that the document at `path` is now `now`. Returns whether that is news, and if so
/// whether it is the first said of the path.
fn note_sent(sent: &mut HashMap<FilePath, Sent>, path: &FilePath, now: &Sent) -> Option<bool> {
    if sent.get(path) == Some(now) {
        return None;
    }
    Some(sent.insert(path.clone(), now.clone()).is_none())
}

/// What to say changed. The first time a path is told it is the whole text, since the edits of
/// a renamed document are of a text nobody has by this path.
fn changes_to_tell(is_first: bool, changes: Changes) -> Changes {
    if is_first { Changes::Replaced } else { changes }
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
        let buffer = match self.hidden_index(&file.path) {
            Some(index) => {
                // Before it leaves the list, so bytes that can't be taken don't lose the document
                self.documents[index].update(bytes)?;
                self.documents.swap_remove(index).into_parts().1
            }
            None => Buffer::from_bytes(bytes)?,
        };
        let hidden = scratch.open_buffer(buffer);
        let hidden_file = self.shown.replace(file);
        self.documents.push(Document::new(hidden_file, hidden));
        Ok(())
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
        if self.shown_path() == Some(path) {
            return Some(scratch.buffer());
        }
        let index = self.hidden_index(path)?;
        Some(self.documents[index].buffer())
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
                language: buffer.language().cloned(),
            };
            if let Some(is_first) = note_sent(&mut self.sent, &file.path, &now) {
                let rope = buffer.rope().clone();
                let changes = scratch.take_changes();
                diagnostics.follow(&file.path, &rope, &changes);
                outputs.push(Output::Document {
                    path: file.path.clone(),
                    language: now.language,
                    version: now.version,
                    rope,
                    changes: changes_to_tell(is_first, changes),
                });
            }
        }
        for document in &mut self.documents {
            let Some(path) = document.path().cloned() else {
                continue;
            };
            let now = Sent {
                version: document.buffer().version(),
                language: document.buffer().language().cloned(),
            };
            let Some(is_first) = note_sent(&mut self.sent, &path, &now) else {
                continue;
            };
            let rope = document.buffer().rope().clone();
            let changes = document.take_changes();
            diagnostics.follow(&path, &rope, &changes);
            outputs.push(Output::Document {
                path,
                language: now.language,
                version: now.version,
                rope,
                changes: changes_to_tell(is_first, changes),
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
    ) -> text_box::Result<Vec<LanguageTag>> {
        let mut wanted = vec![];
        // The text of a language can name another, so what is settled is parsed and looked at
        // again, but not forever
        for _ in 0..SETTLE_PASSES {
            self.parse_shown(scratch)?;
            if !self.settle_injections(scratch, languages, &mut wanted) {
                return Ok(wanted);
            }
        }
        // What the last pass settled is still to parse
        self.parse_shown(scratch)?;
        Ok(wanted)
    }

    /// Brings the syntax of the shown buffer up to date with its text, and puts the buffer back
    /// to plain text if that fails.
    fn parse_shown(&mut self, scratch: &mut Scratch) -> text_box::Result<()> {
        scratch.reparse(&mut self.loader).inspect_err(|_| {
            scratch.set_language(None);
        })
    }

    /// Says what each language that the shown text names and nothing has told about means, and
    /// adds to `wanted` the grammars to ask the frontend for. Returns whether it told any, which
    /// leaves the text to be parsed again.
    fn settle_injections(
        &mut self,
        scratch: &mut Scratch,
        languages: &Languages,
        wanted: &mut Vec<LanguageTag>,
    ) -> bool {
        let names: Vec<Box<str>> = scratch.waiting_injections().map(Box::from).collect();
        let mut settled = false;
        for name in names {
            let tag = languages
                .by_name(&name)
                .filter(|tag| !self.unavailable_grammars.contains(tag));
            let Some(tag) = tag else {
                scratch.resolve_injection(&name, None);
                settled = true;
                continue;
            };
            if let Some(grammar) = self.loader.grammar(tag) {
                scratch.resolve_injection(&name, Some(grammar));
                settled = true;
            } else if self.requested_grammars.insert(tag.clone()) {
                wanted.push(tag.clone());
            }
        }
        settled
    }

    /// Takes in the grammar of `tag` that the frontend answered for, which text in another file
    /// is written in. None means there is none, and the names of the language stay plain text.
    pub(super) fn load_grammar(
        &mut self,
        tag: LanguageTag,
        grammar: Option<GrammarFiles>,
    ) -> syntax::Result<()> {
        self.requested_grammars.remove(&tag);
        let Some(files) = grammar else {
            self.unavailable_grammars.insert(tag);
            return Ok(());
        };
        self.load(tag, &files).map(drop)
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

    /// Records what the frontend said of the language `tag`, gives the grammar to every buffer
    /// written in it, and its widths to the shown buffer. A grammar that fails to load leaves
    /// those buffers as plain text, and the widths are kept all the same.
    pub(super) fn load_language(
        &mut self,
        scratch: &mut Scratch,
        tag: LanguageTag,
        grammar: Option<GrammarFiles>,
        settings: LanguageSettings,
    ) -> syntax::Result<()> {
        self.requested_languages.remove(&tag);
        self.settings.insert(tag.clone(), settings);
        self.apply_settings(scratch);
        let Some(files) = grammar else {
            return Ok(());
        };
        let grammar = self.load(tag, &files)?;
        scratch.attach(&grammar);
        for document in &mut self.documents {
            document.attach(&grammar);
        }
        Ok(())
    }

    /// Loads the grammar of `tag` with its overlays from `files`.
    fn load(&mut self, tag: LanguageTag, files: &GrammarFiles) -> syntax::Result<Arc<Grammar>> {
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
        self.loader.load(
            tag,
            &files.wasm,
            &files.highlights,
            &files.injections,
            &overlays,
        )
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
            .buffer()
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
            "a grammar is asked for only until the frontend answers, and load_grammar moves it from \
             the asked-for to the unavailable when the answer is none"
        );
    }
}

#[cfg(test)]
impl Workspace {
    /// Gives back the loader, so the next editor of a fuzz run starts without making one.
    pub(super) fn into_loader(self) -> Loader {
        self.loader
    }

    /// The text of every document that has a path, the shown one and the others.
    pub(super) fn texts<'a>(&'a self, scratch: &'a Scratch) -> Vec<(&'a FilePath, &'a Rope)> {
        let shown = self
            .shown_path()
            .map(|path| (path, scratch.buffer().rope()));
        let hidden = self
            .documents
            .iter()
            .filter_map(|document| Some((document.path()?, document.buffer().rope())));
        shown.into_iter().chain(hidden).collect()
    }

    /// The paths of the documents that are not shown.
    pub(super) fn hidden_paths(&self) -> Vec<Option<&Path>> {
        self.documents
            .iter()
            .map(|document| document.path().map(FilePath::as_path))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::Config,
        frame::{Area, Rect},
        test_grammar,
    };

    #[test]
    fn a_loaded_grammar_reaches_the_buffers_that_are_not_shown() {
        let mut scratch =
            Scratch::new(Rect::new(0, 0, Area::new(80, 24)), &Config::default()).unwrap();
        let (wasm, highlights) =
            test_grammar::rust_grammar().expect("the grammar of the tests is built");
        let mut workspace = Workspace::new(Loader::new().unwrap());
        let text = "fn a() {}";
        let mut hidden = Buffer::from(text);
        hidden.set_language(Some(LanguageTag::new("rust")));
        workspace.documents.push(Document::new(None, hidden));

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
        workspace.documents[0]
            .buffer_mut()
            .reparse(&mut workspace.loader)
            .unwrap();

        assert_ne!(
            workspace.documents[0]
                .buffer_mut()
                .highlights(0..text.len())
                .count(),
            0,
            "the buffer got the grammar while it was out of sight"
        );
    }
}
