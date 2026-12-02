use std::{
    collections::{HashMap, HashSet},
    iter,
    path::Path,
    sync::Arc,
};

use super::{Error, Result};
use crate::{
    buffer::Buffer,
    config::{LanguageSettings, Languages},
    input::GrammarFiles,
    output::Output,
    scratch::Scratch,
    syntax::{self, Grammar, LanguageTag, Loader, OverlaySource},
    text_box,
};

mod document;
use document::Document;

/// How many times text is parsed again after the languages it names are settled, since the text
/// of one language can name another.
const SETTLE_PASSES: usize = 4;

/// Where a save goes and what it does to the file shown.
#[derive(Debug)]
pub(super) struct SavePlan {
    pub(super) path: Box<Path>,
    /// Whether the save is a copy that leaves the document as dirty as it was.
    pub(super) is_copy: bool,
    /// Whether the save names a document that had no path.
    pub(super) names: bool,
}

/// The files that are open, and the grammars they are written in.
///
/// `documents` holds every open document except the one the scratch shows, whose path is
/// `shown_path`, so each open file lives in exactly one place. The buffer shown is the
/// scratch's, so what changes it takes the scratch.
///
/// After every public call every hidden buffer keeps its own invariants, no path is open twice,
/// a language that is being waited for isn't loaded yet, and a grammar the frontend said it has
/// none of isn't waited for. `check_invariants` checks them.
#[derive(Debug)]
pub(super) struct Workspace {
    documents: Vec<Document>,
    /// The file the scratch's buffer came from, none for a buffer that never had one.
    shown_path: Option<Box<Path>>,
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
    sent: HashMap<Arc<Path>, Sent>,
}

/// What a document was when `Output::Document` last told the frontend of it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sent {
    version: u64,
    language: Option<LanguageTag>,
}

/// Notes that the document at `path` is now `now`. Returns the path to send it with, none when
/// that is what was sent last. A path is allocated the first time only.
fn note_sent(sent: &mut HashMap<Arc<Path>, Sent>, path: &Path, now: &Sent) -> Option<Arc<Path>> {
    let path = match sent.get_key_value(path) {
        Some((_, last)) if last == now => return None,
        Some((known, _)) => Arc::clone(known),
        None => path.into(),
    };
    sent.insert(Arc::clone(&path), now.clone());
    Some(path)
}

impl Workspace {
    pub(super) fn new(loader: Loader) -> Self {
        Self {
            documents: vec![],
            shown_path: None,
            loader,
            requested_languages: HashSet::new(),
            settings: HashMap::new(),
            requested_grammars: HashSet::new(),
            unavailable_grammars: HashSet::new(),
            sent: HashMap::new(),
        }
    }

    /// Shows the file at `path` in `scratch`, reusing its document if it's among the open
    /// documents. The document shown before joins them.
    pub(super) fn show_file(
        &mut self,
        scratch: &mut Scratch,
        path: Box<Path>,
        bytes: &[u8],
    ) -> Result<()> {
        if self.shown_path.as_deref() == Some(&*path) {
            scratch.update(bytes)?;
            return Ok(());
        }
        let buffer = match self
            .documents
            .iter()
            .position(|document| document.path() == Some(&*path))
        {
            Some(index) => {
                // Before it leaves the list, so bytes that can't be taken don't lose the document
                self.documents[index].update(bytes)?;
                self.documents.swap_remove(index).into_parts().1
            }
            None => Buffer::from_bytes(bytes)?,
        };
        let hidden = scratch.open_buffer(buffer);
        let hidden_path = self.shown_path.replace(path);
        self.documents.push(Document::new(hidden_path, hidden));
        Ok(())
    }

    /// Puts an `Output::Document` in `outputs` for every document with a path that changed, in
    /// its text or its language, since the frontend was last told of it, the shown one and the
    /// ones that aren't. A document is told of once for each change, and the first time for
    /// every one.
    pub(super) fn sync(&mut self, scratch: &mut Scratch, outputs: &mut Vec<Output>) {
        if let Some(path) = self.shown_path.as_deref() {
            let buffer = scratch.buffer();
            let now = Sent {
                version: buffer.version(),
                language: buffer.language().cloned(),
            };
            if let Some(path) = note_sent(&mut self.sent, path, &now) {
                outputs.push(Output::Document {
                    path,
                    language: now.language,
                    version: now.version,
                    rope: buffer.rope().clone(),
                    changes: scratch.take_changes(),
                });
            }
        }
        for document in &mut self.documents {
            let Some(path) = document.path() else {
                continue;
            };
            let now = Sent {
                version: document.buffer().version(),
                language: document.buffer().language().cloned(),
            };
            let Some(path) = note_sent(&mut self.sent, path, &now) else {
                continue;
            };
            outputs.push(Output::Document {
                path,
                language: now.language,
                version: now.version,
                rope: document.buffer().rope().clone(),
                changes: document.take_changes(),
            });
        }
    }

    /// Forgets that the grammar of `tag` was asked for, since it isn't coming and a buffer
    /// opened later may ask again.
    pub(super) fn language_failed(&mut self, tag: &LanguageTag) {
        self.requested_languages.remove(tag);
    }

    /// Works out where a save to `target` goes, the file shown if there is none.
    ///
    /// A save to a path writes there. For an unnamed document that names it, so it is clean and
    /// later saves go there. For a named one it is a copy. A path that is another open
    /// document's is refused, since each path is kept in one place.
    pub(super) fn save_plan(&self, target: Option<&Path>) -> Result<SavePlan> {
        let Some(path) = target.or(self.shown_path.as_deref()) else {
            return Err(Error::NoPath);
        };
        let own = self.shown_path.as_deref() == Some(path);
        let names = self.shown_path.is_none();
        if !own
            && self
                .documents
                .iter()
                .any(|document| document.path() == Some(path))
        {
            return Err(Error::PathOpen(path.into()));
        }
        Ok(SavePlan {
            path: path.into(),
            is_copy: !own && !names,
            names,
        })
    }

    /// Names the document shown, which had no path.
    pub(super) fn name_shown(&mut self, path: Box<Path>) {
        self.shown_path = Some(path);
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
    pub(super) fn shown_path(&self) -> Option<&Path> {
        self.shown_path.as_deref()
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
        let paths: Vec<_> = iter::once(self.shown_path.as_deref())
            .chain(self.documents.iter().map(Document::path))
            .flatten()
            .collect();
        for (index, path) in paths.iter().enumerate() {
            assert!(
                !paths[..index].contains(path),
                "show_file reuses the buffer of a file that is open, so {} is in one place",
                path.display()
            );
        }

        assert!(
            self.sent.keys().all(|path| paths.contains(&&**path)),
            "a document is only sent while it is open, and none is ever closed"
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
    pub(super) fn texts<'a>(&'a self, scratch: &'a Scratch) -> Vec<(&'a Path, &'a crop::Rope)> {
        let shown = self
            .shown_path
            .as_deref()
            .map(|path| (path, scratch.buffer().rope()));
        let hidden = self
            .documents
            .iter()
            .filter_map(|document| Some((document.path()?, document.buffer().rope())));
        shown.into_iter().chain(hidden).collect()
    }

    /// The paths of the documents that are not shown.
    pub(super) fn hidden_paths(&self) -> Vec<Option<&Path>> {
        self.documents.iter().map(Document::path).collect()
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

    #[test]
    fn a_save_to_a_path_open_as_another_document_is_refused() {
        let mut scratch =
            Scratch::new(Rect::new(0, 0, Area::new(80, 24)), &Config::default()).unwrap();
        let mut workspace = Workspace::new(Loader::new().unwrap());
        for name in ["a.txt", "b.txt"] {
            workspace
                .show_file(&mut scratch, Path::new(name).into(), b"abc")
                .unwrap();
        }

        let refused = workspace.save_plan(Some(Path::new("a.txt")));

        assert!(
            matches!(refused, Err(Error::PathOpen(_))),
            "a path kept as another document is refused"
        );
    }

    #[test]
    fn a_save_without_a_target_goes_to_the_shown_path() {
        let mut scratch =
            Scratch::new(Rect::new(0, 0, Area::new(80, 24)), &Config::default()).unwrap();
        let mut workspace = Workspace::new(Loader::new().unwrap());
        assert!(
            matches!(workspace.save_plan(None), Err(Error::NoPath)),
            "nothing is shown from a file, so there is no path to save to"
        );

        workspace
            .show_file(&mut scratch, Path::new("a.txt").into(), b"abc")
            .unwrap();

        let plan = workspace.save_plan(None).unwrap();
        assert_eq!(&*plan.path, Path::new("a.txt"));
        assert!(!plan.is_copy, "a save to the shown path is no copy");
        assert!(!plan.names, "and the document already has a name");
    }
}
