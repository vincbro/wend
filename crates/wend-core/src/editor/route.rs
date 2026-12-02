use std::mem;

use super::{Editor, Error, MessageKind, Result};
use crate::{
    input::{
        action::{Action, EditorAction, ScratchAction},
        key::Key,
    },
    output::Output,
};

/// Where keys and actions go: to the overlay while one is open, to the scratch otherwise. What the
/// target asks of the editor itself (save, quit, opening an overlay) runs here, on the state.
impl Editor {
    pub(super) fn key_press(&mut self, key: Key) {
        // A message stays until the next key, which is what the user did after reading it
        self.status_bar.clear_message();
        // An open overlay is first in line for the keys, and takes all of them
        if self.overlays.is_open() {
            let result = self.overlays.key_press(key, &mut self.requests);
            self.outputs.extend(self.overlays.take_output());
            if let Err(error) = result {
                self.fail(&Error::Command(error));
            }
        } else {
            self.scratch.key_press(key, &mut self.requests);
        }
        self.run_requests();
    }

    /// Runs the actions in `requests`, which a key or an answer from the frontend left there.
    pub(super) fn run_requests(&mut self) {
        // Taken out so the requests can run on the editor, then given back for their memory
        let mut requests = mem::take(&mut self.requests);
        for action in requests.drain(..) {
            // What follows an action that failed isn't run, as it may have counted on it
            if let Err(error) = self.try_perform(&action) {
                self.fail(&error);
                break;
            }
        }
        self.requests = requests;
    }

    /// Does `action` without drawing, so the next frame shows it. An action goes to the owner of
    /// its group, whatever has the keys: an open overlay doesn't take a text box action, so a
    /// typed command works on the document and not on the overlay's own text.
    ///
    /// An action that fails is said in the status bar, as with any input.
    pub fn perform(&mut self, action: &Action) {
        if let Err(error) = self.try_perform(action) {
            self.fail(&error);
        }
        self.check_invariants();
    }

    pub(super) fn try_perform(&mut self, action: &Action) -> Result<()> {
        match action {
            Action::Editor(_) | Action::Scratch(_) => self.perform_owned(action),
            Action::TextBox(action) => {
                self.scratch.perform(*action);
                Ok(())
            }
            Action::Overlay(action) => {
                self.overlays.act(*action);
                Ok(())
            }
        }
    }

    /// Does an action of the editor's group or the scratch's, the two the editor runs for the
    /// target that asked.
    fn perform_owned(&mut self, action: &Action) -> Result<()> {
        match action {
            Action::Editor(action) => self.perform_editor(action),
            Action::Scratch(action) => self.perform_scratch(action),
            // Nothing asks the editor to run the others
            Action::TextBox(_) | Action::Overlay(_) => Ok(()),
        }
    }

    /// Does an action of the scratch's group, and writes what it gives back.
    ///
    /// A save with a path writes there. For an unnamed document that names it, so it is clean
    /// and later saves go there. For a named one it is a copy: the document keeps its path and
    /// stays as dirty as it was.
    fn perform_scratch(&mut self, action: &ScratchAction) -> Result<()> {
        match action {
            ScratchAction::Save(target) => {
                let target = target.as_deref().map(|typed| self.places.absolute(typed));
                let plan = self.workspace.save_plan(target.as_deref())?;
                let Some(rope) = self.scratch.act(action, plan.is_copy) else {
                    return Ok(());
                };
                if plan.names {
                    self.workspace.name_shown(plan.path.clone());
                }
                // Said before the frontend writes, a write that fails replaces it with the error
                let message = format!("saved {}", self.places.shown(&plan.path));
                self.status_bar.show(MessageKind::Info, &message);
                // Before the write, so what a server is told is what is on disk
                self.sync_documents();
                self.outputs.push(Output::Write {
                    path: plan.path,
                    rope,
                });
            }
        }
        Ok(())
    }

    /// Closes the open overlay, and stops the command it shows, if it does.
    fn close_overlay(&mut self) {
        self.outputs.extend(self.overlays.close());
    }

    pub(super) fn open_trust(&mut self) -> Result<()> {
        self.close_overlay();
        self.overlays.open_trust(&self.config, self.places.root())?;
        Ok(())
    }

    fn perform_editor(&mut self, action: &EditorAction) -> Result<()> {
        match action {
            EditorAction::Open(path) => self.outputs.push(Output::Read {
                path: self.places.absolute(path),
                line: None,
            }),
            EditorAction::OpenAt { path, line } => self.outputs.push(Output::Read {
                path: self.places.absolute(path),
                line: Some(*line),
            }),
            EditorAction::OpenCommandLine => {
                self.close_overlay();
                self.overlays.open_command(&self.config)?;
            }
            EditorAction::OpenSearch(kind) => {
                self.close_overlay();
                self.overlays.open_search(&self.config, *kind)?;
                self.outputs.extend(self.overlays.take_output());
            }
            EditorAction::OpenTrust => self.open_trust()?,
            EditorAction::CloseOverlay => self.close_overlay(),
            EditorAction::OpenTestOverlay => {
                self.close_overlay();
                self.overlays.open_test(&self.config)?;
            }
            EditorAction::Shell(command) => {
                self.close_overlay();
                let output = self.overlays.open_shell(&self.config, command)?;
                self.outputs.push(output);
            }
            EditorAction::Quit => self.outputs.push(Output::Quit),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{
        config::Config,
        frame::Area,
        input::{
            Failure, Input, Mode,
            action::{Scope, SearchKind, TextBoxAction},
            key::KeyCode,
        },
        places::Places,
    };

    #[test]
    fn a_text_box_action_reaches_the_scratch_under_an_open_overlay() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&Action::Editor(EditorAction::OpenTestOverlay));

        editor.perform(&Action::TextBox(TextBoxAction::Mode(Mode::Insert)));

        assert_eq!(
            editor.mode(),
            Mode::Insert,
            "the scratch owns the action, the overlay has the keys and not the action"
        );
    }

    #[test]
    fn open_asks_the_frontend_to_read_the_file() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::Places(Places::new(
            Path::new("/work"),
            Some(Path::new("/home/x")),
        )));
        let action = Action::parse(Scope::Scratch, "open src/main.rs").unwrap();

        editor.perform(&action);

        assert!(
            editor.drain_outputs().any(
                |output| matches!(output, Output::Read { path, .. } if &*path == Path::new("/work/src/main.rs"))
            ),
            "the path is absolute, from the root"
        );
    }

    fn editor_with_overlay() -> Editor {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&Action::Editor(EditorAction::OpenTestOverlay));
        editor
    }

    fn press(editor: &mut Editor, code: KeyCode) {
        editor.apply(Input::Key(Key::new(code)));
    }

    #[test]
    fn escape_closes_the_overlay_through_its_own_keys() {
        let mut editor = editor_with_overlay();

        press(&mut editor, KeyCode::Esc);

        assert!(!editor.overlays.is_open(), "esc is bound to close_overlay");
    }

    #[test]
    fn a_key_the_overlay_doesnt_bind_stays_in_it() {
        let mut editor = editor_with_overlay();

        press(&mut editor, KeyCode::Char('i'));

        assert!(editor.overlays.is_open(), "nothing closed it");
        assert_eq!(editor.mode(), Mode::Normal, "i didn't reach the scratch");
    }

    #[test]
    fn the_overlay_follows_the_keys_of_the_config_it_opened_with() {
        let config =
            Config::parse("[keys.test.normal]\n\"<esc>\" = []\nx = \"close_overlay\"\n").unwrap();
        let mut editor = Editor::new(Area::new(80, 24), &config).unwrap();
        editor.perform(&Action::Editor(EditorAction::OpenTestOverlay));

        press(&mut editor, KeyCode::Esc);
        assert!(editor.overlays.is_open(), "esc was unbound");
        press(&mut editor, KeyCode::Char('x'));
        assert!(!editor.overlays.is_open(), "x closes it now");
    }

    fn type_text(editor: &mut Editor, text: &str) {
        for character in text.chars() {
            press(editor, KeyCode::Char(character));
        }
    }

    /// The searches the frontend was asked for, as their ids and queries.
    fn searches(editor: &mut Editor) -> Vec<(u64, Box<str>)> {
        editor
            .drain_outputs()
            .filter_map(|output| match output {
                Output::Search { id, query, .. } => Some((id, query)),
                _ => None,
            })
            .collect()
    }

    /// The queries the frontend was asked for.
    fn asked(editor: &mut Editor) -> Vec<Box<str>> {
        searches(editor)
            .into_iter()
            .map(|(_, query)| query)
            .collect()
    }

    #[test]
    fn the_command_line_keeps_its_text_when_closed_and_loses_it_when_run() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&Action::Editor(EditorAction::OpenCommandLine));
        type_text(&mut editor, "q");
        press(&mut editor, KeyCode::Esc);
        press(&mut editor, KeyCode::Esc);
        assert!(!editor.overlays.is_open(), "esc closed it");

        editor.perform(&Action::Editor(EditorAction::OpenCommandLine));
        press(&mut editor, KeyCode::Enter);
        assert!(
            editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Quit)),
            "the q that was typed is still there, and runs"
        );

        editor.perform(&Action::Editor(EditorAction::OpenCommandLine));
        press(&mut editor, KeyCode::Enter);
        assert!(
            !editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Quit)),
            "running it cleared the text, so there is nothing left to run"
        );
    }

    #[test]
    fn the_search_keeps_its_query_when_closed_and_loses_it_when_picked_from() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let open = Action::Editor(EditorAction::OpenSearch(SearchKind::Files));
        editor.perform(&open);
        type_text(&mut editor, "ab");
        press(&mut editor, KeyCode::Esc);
        press(&mut editor, KeyCode::Esc);
        assert!(!editor.overlays.is_open(), "esc closed it");
        drop(asked(&mut editor));

        editor.perform(&open);
        let reasked = searches(&mut editor);
        assert_eq!(
            reasked
                .iter()
                .map(|(_, query)| &**query)
                .collect::<Vec<_>>(),
            ["ab"],
            "it asks again for the query that was left"
        );
        editor.apply(Input::SearchResults {
            id: reasked[0].0,
            text: "a.txt".into(),
        });
        press(&mut editor, KeyCode::Enter);
        assert!(!editor.overlays.is_open(), "picking closed it");
        drop(asked(&mut editor));

        editor.perform(&open);
        assert_eq!(
            asked(&mut editor),
            ["".into()],
            "a search that was picked from starts empty"
        );
    }

    #[test]
    fn a_search_of_another_kind_starts_empty() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&Action::Editor(EditorAction::OpenSearch(SearchKind::Files)));
        type_text(&mut editor, "ab");
        press(&mut editor, KeyCode::Esc);
        press(&mut editor, KeyCode::Esc);
        drop(asked(&mut editor));

        editor.perform(&Action::Editor(EditorAction::OpenSearch(SearchKind::Text)));

        assert_eq!(
            asked(&mut editor),
            ["".into()],
            "the query meant another search"
        );
    }

    #[test]
    fn an_overlay_that_is_closed_follows_a_new_config() {
        let mut editor = editor_with_overlay();
        press(&mut editor, KeyCode::Esc);
        assert!(!editor.overlays.is_open());

        let config =
            Config::parse("[keys.test.normal]\n\"<esc>\" = []\nx = \"close_overlay\"\n").unwrap();
        editor.apply(Input::Config(Box::new(config)));
        editor.perform(&Action::Editor(EditorAction::OpenTestOverlay));

        press(&mut editor, KeyCode::Esc);
        assert!(
            editor.overlays.is_open(),
            "the overlay built before has the new keys"
        );
        press(&mut editor, KeyCode::Char('x'));
        assert!(!editor.overlays.is_open());
    }

    /// The commands the frontend was asked to run, by id.
    fn commands(editor: &mut Editor) -> Vec<(u64, Box<str>)> {
        editor
            .drain_outputs()
            .filter_map(|output| match output {
                Output::Shell { id, command } => Some((id, command)),
                _ => None,
            })
            .collect()
    }

    fn stops(editor: &mut Editor) -> Vec<u64> {
        editor
            .drain_outputs()
            .filter_map(|output| match output {
                Output::ShellStop { id } => Some(id),
                _ => None,
            })
            .collect()
    }

    fn shell(command: &str) -> Action {
        Action::Editor(EditorAction::Shell(command.into()))
    }

    #[test]
    fn a_typed_shell_command_opens_its_window_and_asks_the_frontend_to_run_it() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();

        press(&mut editor, KeyCode::Char(':'));
        type_text(&mut editor, "sh ls | wc");
        press(&mut editor, KeyCode::Enter);

        assert!(editor.overlays.is_open(), "the output window is open");
        assert_eq!(commands(&mut editor), [(1, "ls | wc".into())]);
    }

    #[test]
    fn closing_the_window_of_a_running_command_stops_it() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&shell("yes"));
        let id = commands(&mut editor)[0].0;
        editor.apply(Input::ShellOutput {
            id,
            text: "y\n".into(),
        });

        press(&mut editor, KeyCode::Esc);

        assert!(!editor.overlays.is_open(), "esc closes the window");
        assert_eq!(stops(&mut editor), [id], "and the command stops with it");
    }

    #[test]
    fn a_command_that_ended_keeps_its_window_open_until_the_user_closes_it() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&shell("ls"));
        let id = commands(&mut editor)[0].0;

        editor.apply(Input::ShellOutput {
            id,
            text: "a\n".into(),
        });
        editor.apply(Input::ShellExit {
            id,
            status: Some(1),
        });

        assert!(
            editor.overlays.is_open(),
            "the end of the command doesn't close it"
        );
        press(&mut editor, KeyCode::Esc);
        assert!(!editor.overlays.is_open());
        assert!(
            stops(&mut editor).is_empty(),
            "there is nothing left to stop"
        );
    }

    #[test]
    fn a_command_that_cannot_be_started_is_an_error_and_has_no_window() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&shell("ls"));
        let id = commands(&mut editor)[0].0;

        editor.apply(Input::Failed(Failure::Shell {
            id,
            reason: "no sh".into(),
        }));

        assert!(!editor.overlays.is_open(), "there is nothing to show");
        assert_eq!(editor.message(), Some("cannot run the command: no sh"));
    }

    #[test]
    fn another_overlay_opened_over_the_window_stops_its_command() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&shell("yes"));
        let id = commands(&mut editor)[0].0;

        editor.perform(&Action::Editor(EditorAction::OpenCommandLine));

        assert_eq!(stops(&mut editor), [id]);
    }

    #[test]
    fn save_without_a_path_is_an_error() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();

        editor.perform(&Action::Scratch(ScratchAction::Save(None)));

        assert_eq!(
            editor.message(),
            Some("the file shown has no path to save to"),
            "nothing to write to, and the user is told"
        );
        assert!(
            !editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Write { .. })),
            "and nothing written"
        );
    }

    #[test]
    fn save_writes_the_shown_text_to_its_path() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::File {
            path: Path::new("a.txt").into(),
            bytes: b"abc".as_slice().into(),
            line: None,
        });

        editor.perform(&Action::Scratch(ScratchAction::Save(None)));

        assert!(
            editor.drain_outputs().any(|output| matches!(
                output,
                Output::Write { path, rope } if &*path == Path::new("a.txt") && rope == "abc"
            )),
            "the path of the file and its text"
        );
    }

    #[test]
    fn a_save_says_so_as_info_and_a_failed_write_replaces_it_with_the_error() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::File {
            path: Path::new("a.txt").into(),
            bytes: b"abc".as_slice().into(),
            line: None,
        });

        editor.perform(&Action::Scratch(ScratchAction::Save(None)));

        assert_eq!(editor.message(), Some("saved a.txt"));
        assert_eq!(editor.status_bar.kind(), MessageKind::Info);

        editor.apply(Input::Failed(Failure::Write {
            path: Path::new("a.txt").into(),
            reason: "disk full".into(),
        }));

        assert_eq!(editor.status_bar.kind(), MessageKind::Error);
        assert!(
            editor
                .message()
                .is_some_and(|message| message.contains("disk full"))
        );
    }

    fn written(editor: &mut Editor) -> Vec<(Box<Path>, String)> {
        editor
            .drain_outputs()
            .filter_map(|output| match output {
                Output::Write { path, rope } => Some((path, rope.to_string())),
                _ => None,
            })
            .collect()
    }

    fn save_to(path: &str) -> Action {
        Action::parse(Scope::Scratch, &format!("write {path}")).unwrap()
    }

    #[test]
    fn writing_an_unnamed_document_to_a_path_names_it() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&Action::TextBox(TextBoxAction::Mode(Mode::Insert)));
        editor.perform(&Action::TextBox(TextBoxAction::Insert('x')));

        editor.perform(&save_to("new.txt"));
        editor.perform(&Action::Scratch(ScratchAction::Save(None)));

        let writes = written(&mut editor);
        assert_eq!(
            writes,
            vec![
                (Path::new("/new.txt").into(), "x".to_owned()),
                (Path::new("/new.txt").into(), "x".to_owned())
            ],
            "the second save goes to the name it was given"
        );
    }

    #[test]
    fn writing_a_named_document_to_another_path_is_a_copy() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::File {
            path: Path::new("/a.txt").into(),
            bytes: b"abc".as_slice().into(),
            line: None,
        });
        editor.perform(&Action::TextBox(TextBoxAction::Mode(Mode::Insert)));
        editor.perform(&Action::TextBox(TextBoxAction::Insert('x')));

        editor.perform(&save_to("b.txt"));
        editor.perform(&Action::Scratch(ScratchAction::Save(None)));

        let writes = written(&mut editor);
        assert_eq!(writes[0].0.as_ref(), Path::new("/b.txt"));
        assert_eq!(
            writes[1].0.as_ref(),
            Path::new("/a.txt"),
            "the document kept its path"
        );
    }

    #[test]
    fn a_copy_leaves_the_document_dirty() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::File {
            path: Path::new("/a.txt").into(),
            bytes: b"abc".as_slice().into(),
            line: None,
        });
        editor.perform(&Action::TextBox(TextBoxAction::Mode(Mode::Insert)));
        editor.perform(&Action::TextBox(TextBoxAction::Insert('x')));
        editor.perform(&save_to("b.txt"));

        editor.perform(&Action::TextBox(TextBoxAction::Revert));

        assert!(
            !editor.scratch.buffer().rope().to_string().contains('x'),
            "a revert goes back to the file's text, not to the copy's"
        );
    }

    #[test]
    fn writing_to_a_path_open_as_another_document_is_refused() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        for name in ["/a.txt", "/b.txt"] {
            editor.apply(Input::File {
                path: Path::new(name).into(),
                bytes: b"abc".as_slice().into(),
                line: None,
            });
        }

        editor.perform(&save_to("a.txt"));

        assert!(
            editor
                .message()
                .is_some_and(|message| message.contains("already open"))
        );
        assert!(written(&mut editor).is_empty(), "nothing written");
    }

    fn places_in(root: &str) -> Input {
        Input::Places(Places::new(Path::new(root), Some(Path::new("/home/x"))))
    }

    fn asked_to_read(editor: &mut Editor) -> Vec<Box<Path>> {
        editor
            .drain_outputs()
            .filter_map(|output| match output {
                Output::Read { path, .. } => Some(path),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_tilde_in_a_path_typed_is_the_home() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(places_in("/work"));

        editor.perform(&Action::parse(Scope::Scratch, "open ~/notes/a.md").unwrap());

        assert_eq!(
            asked_to_read(&mut editor),
            [Box::<Path>::from(Path::new("/home/x/notes/a.md"))]
        );
    }

    #[test]
    fn a_file_written_to_a_typed_path_is_the_one_opened_with_another_spelling() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(places_in("/work"));
        editor.perform(&save_to("b.txt"));
        let written_to = written(&mut editor);

        editor.perform(&Action::parse(Scope::Scratch, "open /work/./src/../b.txt").unwrap());

        assert_eq!(
            asked_to_read(&mut editor),
            [written_to[0].0.clone()],
            "both spellings are one path, so there is one document"
        );
    }

    #[test]
    fn a_path_is_said_relative_to_the_root_when_it_is_in_it() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(places_in("/work"));
        editor.apply(Input::File {
            path: Path::new("/work/src/a.txt").into(),
            bytes: b"abc".as_slice().into(),
            line: None,
        });

        editor.perform(&Action::Scratch(ScratchAction::Save(None)));
        assert_eq!(editor.message(), Some("saved src/a.txt"), "in the root");

        editor.apply(Input::Failed(Failure::Read {
            path: Path::new("/home/x/notes.md").into(),
            reason: "gone".into(),
        }));
        assert_eq!(
            editor.message(),
            Some("failed to read ~/notes.md: gone"),
            "in the home"
        );

        editor.apply(Input::Failed(Failure::Write {
            path: Path::new("/etc/hosts").into(),
            reason: "denied".into(),
        }));
        assert_eq!(
            editor.message(),
            Some("failed to write /etc/hosts: denied"),
            "anywhere else"
        );
    }

    #[test]
    fn bytes_that_are_not_text_leave_a_document_that_is_open_where_it_was() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        for name in ["/a.txt", "/b.txt"] {
            editor.apply(Input::File {
                path: Path::new(name).into(),
                bytes: b"abc".as_slice().into(),
                line: None,
            });
        }

        editor.apply(Input::File {
            path: Path::new("/a.txt").into(),
            bytes: b"\xff".as_slice().into(),
            line: None,
        });

        assert!(editor.message().is_some(), "the user is told");
        assert_eq!(
            editor.workspace.hidden_paths(),
            [None, Some(Path::new("/a.txt"))],
            "the unnamed document and the one that was hidden are still there"
        );
    }

    /// What the editor in `/p` answers after `keys` in the list that asks about trust.
    fn answered(keys: &[KeyCode]) -> Option<bool> {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::Places(Places::new(Path::new("/p"), None)));
        editor.apply(Input::AskTrust);
        for &code in keys {
            press(&mut editor, code);
        }
        editor.drain_outputs().find_map(|output| match output {
            Output::Trust { folder, trusted } if &*folder == Path::new("/p") => Some(trusted),
            _ => None,
        })
    }

    #[test]
    fn enter_picks_the_trust_line_the_cursor_is_on_and_starts_on_no() {
        assert_eq!(answered(&[KeyCode::Enter]), Some(false));
        assert_eq!(answered(&[KeyCode::Char('j'), KeyCode::Enter]), Some(true));
        assert_eq!(
            answered(&[KeyCode::Esc, KeyCode::Enter]),
            None,
            "closing picks nothing"
        );
    }

    #[test]
    fn the_trust_command_opens_the_list_again() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();

        press(&mut editor, KeyCode::Char(':'));
        type_text(&mut editor, "trust");
        press(&mut editor, KeyCode::Enter);
        press(&mut editor, KeyCode::Enter);

        assert!(
            editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Trust { .. })),
            "the list was open and answered"
        );
    }
}
