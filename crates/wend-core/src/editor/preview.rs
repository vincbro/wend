//! The file shown beside the search: asking the frontend for it, and highlighting what comes.

use std::path::Path;

use wend_syntax::Highlighter;
use wend_text::buffer::Buffer;

use super::{Editor, PreviewFile, Result, workspace::Dressed};
use crate::output::Output;

impl Editor {
    /// Asks the frontend for the file the search wants to preview, when that changed.
    pub(super) fn ask_for_preview(&mut self) {
        if let Some((id, path)) = self.overlays.take_preview_request() {
            let path = self.places.expand(&path);
            self.outputs.push(Output::Preview { id, path });
        }
    }

    /// Shows what the frontend found for preview `id`. A file that is open is shown with the
    /// buffer of its document, so it is the text as it is edited, parsed already.
    pub(super) fn take_preview(&mut self, id: u64, file: PreviewFile) -> Result<()> {
        let file = match self.overlays.show_explorer_preview(id, file) {
            Ok((shown, path)) => {
                let language = self.config.languages.detect(&path).cloned();
                let tab_width = self.config.text.tab_width;
                let languages = &self.config.languages;
                let dressed = self
                    .workspace
                    .dress(shown, language, tab_width, languages)?;
                self.ask_about(dressed, path.into_boxed_path());
                self.is_stale = true;
                return Ok(());
            }
            Err(file) => file,
        };
        let (buffer, highlighter) = match file {
            PreviewFile::Text { path, text } => {
                match self.workspace.pair_of(&self.scratch, &path) {
                    Some((open, highlighter)) => (open.clone(), highlighter.clone()),
                    None => (Buffer::from(&*text), Highlighter::new()),
                }
            }
            PreviewFile::Unavailable { reason } => (Buffer::from(&*reason), Highlighter::new()),
        };
        if self.overlays.show_preview(id, buffer, highlighter) {
            self.highlight_preview()?;
        }
        Ok(())
    }

    /// Highlights the preview if the grammar of its file is loaded, and asks for the grammar if
    /// nobody has yet.
    pub(super) fn highlight_preview(&mut self) -> Result<()> {
        let Some((shown, name)) = self.overlays.preview_text_mut() else {
            return Ok(());
        };
        let language = self.config.languages.detect(name).cloned();
        let path = self.places.expand(name);
        let tab_width = self.config.text.tab_width;
        let dressed = self
            .workspace
            .dress(shown, language, tab_width, &self.config.languages)?;
        self.ask_about(dressed, path);
        Ok(())
    }

    /// Asks the frontend about what a text box was dressed without: the language of a file at
    /// `path`, and the grammars of the languages in its text.
    pub(super) fn ask_about(&mut self, dressed: Dressed, path: Box<Path>) {
        if let Some(tag) = dressed.language {
            self.outputs.push(Output::Language { tag, path });
        }
        let grammars = dressed.grammars.into_iter();
        self.outputs
            .extend(grammars.map(|tag| Output::Grammar { tag }));
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use wend_term::frame::Area;

    use super::*;
    use crate::{
        FilePath,
        config::Config,
        input::{
            Input,
            action::{Action, EditorAction, SearchKind},
            key::{Key, KeyCode},
        },
    };

    #[test]
    fn the_preview_of_an_open_file_is_the_buffer_of_its_document() {
        let mut editor = Editor::new(Area::new(160, 30), &Config::default()).unwrap();
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        editor.apply(Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: b"on disk".as_slice().into(),
            line: None,
        });
        for code in [KeyCode::Char('i'), KeyCode::Char('x'), KeyCode::Esc] {
            editor.apply(Input::Key(Key::new(code)));
        }
        editor.perform(&Action::Editor(EditorAction::OpenSearch(SearchKind::Files)));
        editor.apply(Input::SearchResults {
            id: 1,
            text: "a.txt".into(),
        });
        let id = editor
            .drain_outputs()
            .find_map(|output| {
                if let Output::Preview { id, .. } = output {
                    Some(id)
                } else {
                    None
                }
            })
            .expect("a preview is asked for");

        editor.apply(Input::Preview {
            id,
            file: PreviewFile::Text {
                path,
                text: "on disk".into(),
            },
        });

        let document = editor.scratch.buffer();
        let (preview, _) = editor.overlays.preview_text_mut().unwrap();
        let shown = preview.buffer();
        assert_eq!(shown.rope(), document.rope(), "the text as it is edited");
        assert!(shown.is_dirty(), "unsaved like the document");
        assert_eq!(shown.version(), document.version(), "and not a new buffer");
    }
}
