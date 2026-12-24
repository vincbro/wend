use std::{mem, path::Path};

use wend_text::TextAction;

use super::{Editor, Error, Result, Surface};
use crate::{
    input::{
        action::{Action, EditorAction, ScratchAction, TextBoxAction},
        key::Key,
    },
    output::{HarnessOutput, Output, SaveTarget},
    overlay::widgets::PreviewContext,
};

/// Where keys and actions go: to the overlay while one is open, to the scratch otherwise. What the
/// target asks of the editor itself (save, quit, opening an overlay) runs here, on the state.
impl Editor {
    pub(super) fn key_press(&mut self, key: Key) {
        if self.dismiss_docs(key) {
            return;
        }
        // An open overlay is first in line for the keys, and takes all of them
        let taken = self.overlays.key_press(
            key,
            &mut self.scratch,
            &mut self.requests,
            &mut self.outputs,
        );
        if let Some(result) = taken {
            self.show_picked_log();
            self.show_picked_diagnostic();
            self.do_picked_action();
            self.apply_picked_flow();
            self.apply_picked_quick_note();
            if let Err(error) = result {
                self.fail(&Error::from(error));
            }
        } else {
            self.surface_key_press(key);
        }
        self.run_requests();
    }

    fn surface_key_press(&mut self, key: Key) {
        match self.surface {
            Surface::Scratch => {
                let was_pending = self.scratch.text_box().is_combo_pending();
                self.scratch.key_press(key, &mut self.requests);
                if was_pending != self.scratch.text_box().is_combo_pending() {
                    self.is_stale = true;
                }
            }
            Surface::Harness => {
                self.harness
                    .key_press(key, &mut self.requests, &mut self.outputs);
                self.is_stale = true;
            }
        }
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
    /// An action that fails is said in a message, as with any input.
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

    /// Does an action of the scratch's group: going to a diagnostic, or asking the frontend to
    /// write the text.
    ///
    /// A save without a path writes the document to its own, one with a path writes there.
    /// What that does to the document is decided when the frontend answers with `Input::Saved`,
    /// so one whose write fails is left as it was.
    fn perform_scratch(&mut self, action: &ScratchAction) -> Result<()> {
        let to = match action {
            ScratchAction::NextDiagnostic
            | ScratchAction::PreviousDiagnostic
            | ScratchAction::FirstDiagnostic
            | ScratchAction::LastDiagnostic => {
                self.go_to_diagnostic(action);
                return Ok(());
            }
            ScratchAction::Save(None) => {
                let (Some(path), Some(name)) =
                    (self.workspace.shown_path(), self.workspace.shown_name())
                else {
                    return Err(Error::NoPath);
                };
                SaveTarget::Own {
                    path: path.clone(),
                    name: name.into(),
                }
            }
            ScratchAction::Save(Some(typed)) => SaveTarget::Typed {
                path: self.places.expand(typed),
                taken: self.workspace.hidden_files(),
                from: self.workspace.shown_path().cloned(),
            },
        };
        // Before the write, so what a server is told is never behind what is on disk
        self.sync_documents();
        let rope = self.scratch.buffer().rope().clone();
        self.outputs.push(Output::Save { to, rope });
        self.saves.asked();
        Ok(())
    }

    /// Closes every open overlay, and stops the command one shows, if it does.
    pub(super) fn close_overlays(&mut self) {
        self.overlays.close_all(&mut self.outputs);
    }

    pub(super) fn open_trust(&mut self) {
        self.overlays
            .open_trust(self.places.root(), &mut self.outputs);
    }

    fn open_progress_overlay(&mut self) {
        self.close_overlays();
        self.harness.ensure_initialized(&mut self.outputs);
        self.outputs
            .push(Output::Harness(HarnessOutput::RefreshState));
        let stats = self.harness.progress_stats();
        self.overlays
            .open_tasks(self.harness.tasks(), stats, &mut self.outputs);
        self.is_stale = true;
    }

    fn open_quick_note(&mut self) {
        let preview_context = self.overlays.focused_preview_context();
        self.close_overlays();
        let context = preview_context.unwrap_or_else(|| self.surface_context_snippet());
        self.overlays.open_quick_note(
            &context.source,
            context.start_line,
            context.end_line,
            &context.snippet,
        );
        self.is_stale = true;
    }

    fn surface_context_snippet(&self) -> PreviewContext {
        match self.surface {
            Surface::Scratch => {
                let source: Box<str> = if self.shown_name.is_empty() {
                    "[scratch]".into()
                } else {
                    self.shown_name.as_str().into()
                };
                let (snippet, start_line, end_line) = self.scratch.context_snippet();
                PreviewContext {
                    source,
                    snippet: snippet.into(),
                    start_line,
                    end_line,
                }
            }
            Surface::Harness => {
                let (snippet, start_line, end_line) =
                    self.harness.active_text_box().text().context_snippet();
                PreviewContext {
                    source: "[harness]".into(),
                    snippet: snippet.into(),
                    start_line,
                    end_line,
                }
            }
        }
    }

    /// Asks the frontend for the file `path` names, which covers the text until it comes.
    fn read(&mut self, path: &Path, line: Option<usize>) {
        self.outputs.push(Output::Read {
            path: self.places.expand(path),
            line,
        });
        self.reads.asked();
    }

    fn perform_editor(&mut self, action: &EditorAction) -> Result<()> {
        match action {
            EditorAction::Open(path) => self.read(path, None),
            EditorAction::OpenAt { path, line } => self.read(path, Some(*line)),
            EditorAction::OpenCommandLine => self.overlays.open_command(&mut self.outputs),
            EditorAction::OpenSearch(kind) => {
                self.overlays.open_search(*kind, &mut self.outputs);
                self.outputs.extend(self.overlays.take_output());
            }
            EditorAction::OpenHarness => {
                self.close_overlays();
                self.surface = Surface::Harness;
                self.harness.ensure_initialized(&mut self.outputs);
                self.is_stale = true;
            }
            EditorAction::OpenRunners => self.open_runners_overlay(),
            EditorAction::OpenExplorer => {
                self.close_overlays();
                self.overlays
                    .open_file_explorer(self.places.root(), &mut self.outputs);
                self.is_stale = true;
            }
            EditorAction::OpenProgress => self.open_progress_overlay(),
            EditorAction::OpenInbox => {
                self.close_overlays();
                self.harness.ensure_initialized(&mut self.outputs);
                self.outputs
                    .push(Output::Harness(HarnessOutput::RefreshState));
                self.overlays.open_inbox(self.harness.inbox());
                self.is_stale = true;
            }
            EditorAction::OpenFlow => {
                self.close_overlays();
                self.harness.ensure_initialized(&mut self.outputs);
                self.overlays.open_flow(self.harness.flow());
                self.is_stale = true;
            }
            EditorAction::OpenQuickNote => self.open_quick_note(),
            EditorAction::CancelRun => {
                self.harness.cancel_pending();
                self.outputs.push(Output::Harness(HarnessOutput::CancelRun));
            }
            EditorAction::OpenLineDiagnostics => {
                self.close_overlays();
                self.focus_diagnostics();
            }
            EditorAction::OpenFileDiagnostics => {
                self.close_overlays();
                self.open_diagnostics();
            }
            EditorAction::ShowHover => self.ask_for_docs(),
            EditorAction::OpenHover => self.focus_docs(),
            EditorAction::OpenActions => self.ask_for_actions(),
            EditorAction::Complete => self.complete(),
            EditorAction::CompleteNext => self.move_in_menu(1),
            EditorAction::CompleteNextOrTab => {
                if self.has_menu() {
                    self.move_in_menu(1);
                } else {
                    self.scratch
                        .perform(TextBoxAction::Text(TextAction::Insert('\t')));
                }
            }
            EditorAction::CompleteAcceptOrNewline => {
                if self.has_menu() {
                    self.accept_completion();
                } else {
                    self.scratch
                        .perform(TextBoxAction::Text(TextAction::Insert('\n')));
                }
            }
            EditorAction::CompletePrevious => self.move_in_menu(-1),
            EditorAction::CompleteAccept => self.accept_completion(),
            EditorAction::CompleteClose => self.close_completion(),
            EditorAction::OpenServers => self.open_servers(),
            EditorAction::OpenTrust => self.open_trust(),
            EditorAction::OpenTestOverlay => self.overlays.open_test(&mut self.outputs),
            EditorAction::Shell(command) => self.overlays.open_shell(command, &mut self.outputs),
            EditorAction::Quit => {
                let unsaved = self.workspace.unsaved(&self.scratch);
                if !unsaved.is_empty() {
                    return Err(Error::Unsaved(unsaved));
                }
                self.outputs.push(Output::Quit);
            }
            EditorAction::ForceQuit => self.outputs.push(Output::Quit),
        }
        Ok(())
    }

    fn open_runners_overlay(&mut self) {
        self.close_overlays();
        self.harness.ensure_initialized(&mut self.outputs);
        let runner = self.harness.active_runner().to_owned();
        let models = self.harness.models_for(&runner);
        if models.is_empty() {
            self.outputs
                .push(Output::Harness(HarnessOutput::FetchModels {
                    runner: runner.clone().into(),
                }));
        }
        self.overlays.open_runners(
            &runner,
            self.harness.model_overrides(),
            self.harness.runner_usage(),
            models,
        );
        self.is_stale = true;
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, time::Duration};

    use toml_edit::de;
    use wend_term::frame::Area;
    use wend_text::Mode;

    use super::{super::workspace::testing::hidden_paths, *};
    use crate::{
        FilePath,
        config::Config,
        editor::MessageKind,
        input::{
            Failure, Input, Message, ShellEvent,
            action::{Scope, SearchKind, TextBoxAction},
            key::KeyCode,
        },
        places::Places,
        server::{ServerKey, ServerState},
    };

    /// The path of `name` in the root of the file system.
    fn file_path(name: &str) -> FilePath {
        FilePath::new(&Path::new("/").join(name)).unwrap()
    }

    #[test]
    fn a_text_box_action_reaches_the_scratch_under_an_open_overlay() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&Action::Editor(EditorAction::OpenTestOverlay));

        editor.perform(&Action::TextBox(TextBoxAction::Text(TextAction::Mode(
            Mode::Insert,
        ))));

        assert_eq!(
            editor.mode(),
            Mode::Insert,
            "the scratch owns the action, the overlay has the keys and not the action"
        );
    }

    #[test]
    fn open_asks_the_frontend_to_read_the_file() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(places_in("/work"));
        let action = Action::parse(Scope::Scratch, "open src/main.rs").unwrap();

        editor.perform(&action);

        assert!(
            editor.drain_outputs().any(
                |output| matches!(output, Output::Read { path, .. } if &*path == Path::new("/work/src/main.rs"))
            ),
            "the path is absolute, from the root"
        );
    }

    fn quits(editor: &mut Editor) -> bool {
        editor
            .drain_outputs()
            .any(|output| matches!(output, Output::Quit))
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
    fn escape_closes_an_overlay_that_has_no_use_for_it() {
        let mut editor = editor_with_overlay();

        press(&mut editor, KeyCode::Esc);

        assert!(
            !editor.overlays.is_open(),
            "nothing in it had a use for esc"
        );
    }

    #[test]
    fn escape_in_a_server_log_goes_back_to_the_list_of_servers() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::Server {
            key: ServerKey {
                name: "ra".into(),
                root: Path::new("/p").into(),
            },
            state: ServerState::Ready,
        });
        editor.perform(&Action::Editor(EditorAction::OpenServers));
        press(&mut editor, KeyCode::Enter);

        press(&mut editor, KeyCode::Esc);
        assert!(editor.overlays.is_open(), "only the log closed");

        press(&mut editor, KeyCode::Esc);
        assert!(!editor.overlays.is_open(), "then the list");
    }

    /// The list of the servers, open with one server in it and the cursor on its first
    /// character.
    fn editor_with_server_list() -> Editor {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::Server {
            key: ServerKey {
                name: "ra".into(),
                root: Path::new("/p").into(),
            },
            state: ServerState::Ready,
        });
        editor.perform(&Action::Editor(EditorAction::OpenServers));
        editor
    }

    #[test]
    fn escape_drops_a_selection_in_an_overlay_before_it_closes_it() {
        let mut editor = editor_with_server_list();
        // An overlay has no size until it is drawn, and a motion needs one
        drop(editor.frame());
        press(&mut editor, KeyCode::Char('x'));

        press(&mut editor, KeyCode::Esc);
        assert!(editor.overlays.is_open(), "the selection used the key");

        press(&mut editor, KeyCode::Esc);
        assert!(!editor.overlays.is_open(), "nothing was left to use it");
    }

    #[test]
    fn escape_leaves_select_mode_in_an_overlay_before_it_closes_it() {
        let mut editor = editor_with_server_list();
        press(&mut editor, KeyCode::Char('v'));

        press(&mut editor, KeyCode::Esc);
        assert!(editor.overlays.is_open(), "leaving the mode used the key");

        press(&mut editor, KeyCode::Esc);
        assert!(!editor.overlays.is_open(), "nothing was left to use it");
    }

    #[test]
    fn escape_cancels_a_combo_in_an_overlay_before_it_closes_it() {
        let mut editor = editor_with_server_list();
        press(&mut editor, KeyCode::Char('g'));

        press(&mut editor, KeyCode::Esc);
        assert!(editor.overlays.is_open(), "the combo used the key");

        press(&mut editor, KeyCode::Esc);
        assert!(!editor.overlays.is_open(), "nothing was left to use it");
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
        let config = Config::parse("[keys.test.normal]\nx = \"quit\"\n").unwrap();
        let mut editor = Editor::new(Area::new(80, 24), &config).unwrap();
        editor.perform(&Action::Editor(EditorAction::OpenTestOverlay));

        press(&mut editor, KeyCode::Char('x'));
        assert!(quits(&mut editor), "x is bound by the config");
    }

    fn type_text(editor: &mut Editor, text: &str) {
        for character in text.chars() {
            press(editor, KeyCode::Char(character));
        }
    }

    #[test]
    fn a_command_that_does_not_exist_closes_the_command_line_and_says_so() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.perform(&Action::Editor(EditorAction::OpenCommandLine));
        type_text(&mut editor, "nonsense");

        press(&mut editor, KeyCode::Enter);

        assert!(!editor.overlays.is_open());
        assert_eq!(editor.message(), Some("unknown action `nonsense`"));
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

        let config = Config::parse("[keys.test.normal]\nx = \"quit\"\n").unwrap();
        editor.apply(Input::Config(Box::new(config)));
        editor.perform(&Action::Editor(EditorAction::OpenTestOverlay));

        press(&mut editor, KeyCode::Char('x'));
        assert!(
            quits(&mut editor),
            "the overlay built before has the new keys"
        );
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
        editor.apply(Input::Shell {
            id,
            event: ShellEvent::Output("y\n".into()),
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

        editor.apply(Input::Shell {
            id,
            event: ShellEvent::Output("a\n".into()),
        });
        editor.apply(Input::Shell {
            id,
            event: ShellEvent::Exit(Some(1)),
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

        editor.apply(Input::Message(Message::Failed(Failure::Shell {
            id,
            reason: "no sh".into(),
        })));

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
                .any(|output| matches!(output, Output::Save { .. })),
            "and nothing written"
        );
    }

    #[test]
    fn save_writes_the_shown_text_to_its_path() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::File {
            path: file_path("a.txt"),
            name: Path::new("/").join("a.txt").into(),
            bytes: b"abc".as_slice().into(),
            line: None,
        });

        editor.perform(&Action::Scratch(ScratchAction::Save(None)));

        assert!(
            editor.drain_outputs().any(|output| matches!(
                output,
                Output::Save { to: SaveTarget::Own { path, .. }, rope }
                    if path == file_path("a.txt") && rope == "abc"
            )),
            "the path of the file and its text"
        );
    }

    #[test]
    fn a_save_is_said_and_the_document_clean_only_once_it_is_written() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        open(&mut editor, "a.txt");
        type_x(&mut editor);

        editor.perform(&Action::Scratch(ScratchAction::Save(None)));

        assert!(editor.scratch.buffer().is_dirty(), "nothing is written yet");
        assert_eq!(editor.message(), None);

        answer_save(&mut editor, "a.txt");

        assert!(!editor.scratch.buffer().is_dirty());
        assert_eq!(editor.message(), Some("saved a.txt"));
        assert_eq!(kind(&editor), Some(MessageKind::Info));
    }

    #[test]
    fn a_save_that_fails_leaves_the_document_unsaved() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        open(&mut editor, "a.txt");
        type_x(&mut editor);
        editor.perform(&Action::Scratch(ScratchAction::Save(None)));

        editor.apply(Input::Message(Message::Failed(Failure::Write {
            path: Path::new("a.txt").into(),
            reason: "disk full".into(),
        })));

        assert!(editor.scratch.buffer().is_dirty());
        assert_eq!(kind(&editor), Some(MessageKind::Error));
        editor.perform(&Action::TextBox(TextBoxAction::Text(TextAction::Revert)));
        assert_eq!(
            editor.scratch.buffer().rope().to_string(),
            "abc",
            "a revert goes back to what is on disk"
        );
    }

    /// The saves to a typed path the editor asked for: the path, and what is `taken`.
    fn saves_as(editor: &mut Editor) -> Vec<(Box<Path>, Box<[FilePath]>)> {
        editor
            .drain_outputs()
            .filter_map(|output| match output {
                Output::Save {
                    to: SaveTarget::Typed { path, taken, .. },
                    ..
                } => Some((path, taken)),
                _ => None,
            })
            .collect()
    }

    /// The paths of the saves to a document's own file the editor asked for.
    fn written(editor: &mut Editor) -> Vec<FilePath> {
        editor
            .drain_outputs()
            .filter_map(|output| match output {
                Output::Save {
                    to: SaveTarget::Own { path, .. },
                    ..
                } => Some(path),
                _ => None,
            })
            .collect()
    }

    fn save_to(path: &str) -> Action {
        Action::parse(Scope::Scratch, &format!("write {path}")).unwrap()
    }

    /// Answers the save the editor asks for, as the frontend would after writing it to `to`.
    fn answer_save(editor: &mut Editor, to: &str) {
        let saved = editor.drain_outputs().find_map(|output| {
            let Output::Save { to: target, rope } = output else {
                return None;
            };
            let (name, from) = match target {
                SaveTarget::Own { path, name } => (name, Some(path)),
                SaveTarget::Typed { path, from, .. } => (path, from),
            };
            Some(Input::Saved {
                path: file_path(to),
                name,
                from,
                rope,
            })
        });
        editor.apply(saved.expect("the editor asks for the save"));
    }

    /// The kind of the newest message.
    fn kind(editor: &Editor) -> Option<MessageKind> {
        editor.messages().last().map(|(kind, _)| kind)
    }

    fn open(editor: &mut Editor, name: &str) {
        editor.apply(Input::File {
            path: file_path(name),
            name: Path::new("/").join(name).into(),
            bytes: b"abc".as_slice().into(),
            line: None,
        });
    }

    fn type_x(editor: &mut Editor) {
        editor.perform(&Action::TextBox(TextBoxAction::Text(TextAction::Mode(
            Mode::Insert,
        ))));
        editor.perform(&Action::TextBox(TextBoxAction::Text(TextAction::Insert(
            'x',
        ))));
    }

    #[test]
    fn writing_an_unnamed_document_to_a_path_names_it_once_it_is_written() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        type_x(&mut editor);

        editor.perform(&save_to("new.txt"));
        answer_save(&mut editor, "real.txt");

        assert_eq!(editor.message(), Some("saved new.txt"), "by the name typed");
        assert!(!editor.scratch.buffer().is_dirty());
        editor.perform(&Action::Scratch(ScratchAction::Save(None)));
        assert_eq!(
            written(&mut editor),
            [file_path("real.txt")],
            "the next save goes to the file it resolved to"
        );
    }

    #[test]
    fn writing_a_named_document_to_another_path_is_a_copy() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        open(&mut editor, "a.txt");
        type_x(&mut editor);

        editor.perform(&save_to("b.txt"));
        answer_save(&mut editor, "b.txt");

        assert!(
            editor.scratch.buffer().is_dirty(),
            "its own file is as it was"
        );
        editor.perform(&Action::Scratch(ScratchAction::Save(None)));
        assert_eq!(
            written(&mut editor),
            [file_path("a.txt")],
            "the document kept its path"
        );
    }

    #[test]
    fn writing_a_document_to_another_name_of_its_file_saves_it() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        open(&mut editor, "a.txt");
        type_x(&mut editor);

        editor.perform(&save_to("link"));
        answer_save(&mut editor, "a.txt");

        assert!(!editor.scratch.buffer().is_dirty());
    }

    #[test]
    fn a_save_to_a_typed_path_says_which_files_it_may_not_write_over() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        open(&mut editor, "a.txt");
        open(&mut editor, "b.txt");

        editor.perform(&save_to("a.txt"));

        let saves = saves_as(&mut editor);
        assert_eq!(&*saves[0].1, [file_path("a.txt")]);
    }

    #[test]
    fn a_renamed_file_keeps_its_document_and_is_saved_to_its_new_path() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        open(&mut editor, "a.txt");
        type_x(&mut editor);
        editor.drain_outputs().for_each(drop);

        editor.apply(Input::Renamed {
            from: file_path("a.txt"),
            to: file_path("b.txt"),
        });
        let outputs: Vec<_> = editor.drain_outputs().collect();
        assert!(
            outputs.iter().any(
                |output| matches!(output, Output::Close { path } if *path == file_path("a.txt"))
            ),
            "the old path is closed"
        );
        assert!(
            outputs.iter().any(|output| matches!(
                output,
                Output::Document { path, .. }
                    if *path == file_path("b.txt")
            )),
            "a server is told of the new path as of a new document"
        );

        editor.perform(&Action::Scratch(ScratchAction::Save(None)));
        assert_eq!(written(&mut editor), [file_path("b.txt")]);
    }

    fn places_in(root: &str) -> Input {
        Input::Start {
            places: Places::new(Path::new(root), Some(Path::new("/home/x"))),
            is_trusted: true,
        }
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

    fn screen(editor: &mut Editor) -> String {
        let frame = editor.frame();
        (0..frame.area().rows)
            .flat_map(|row| {
                frame
                    .row(row)
                    .iter()
                    .map(|cell| cell.grapheme.as_str_sanitize())
                    .chain(Some("\n"))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn the_text_is_covered_from_the_open_until_the_file_comes_or_fails() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        open(&mut editor, "a.txt");
        assert!(!screen(&mut editor).contains("Loading"));

        editor.perform(&Action::parse(Scope::Scratch, "open b.txt").unwrap());
        assert!(screen(&mut editor).contains("Loading"), "from the key");

        editor.apply(Input::Message(Message::Failed(Failure::Read {
            path: Path::new("b.txt").into(),
            reason: "gone".into(),
        })));
        assert!(
            !screen(&mut editor).contains("Loading"),
            "a failure ends it"
        );

        editor.perform(&Action::parse(Scope::Scratch, "open c.txt").unwrap());
        editor.apply(Input::File {
            path: file_path("c.txt"),
            name: Path::new("/c.txt").into(),
            bytes: Box::from(&b"see"[..]),
            line: None,
        });
        let shown = screen(&mut editor);
        assert!(!shown.contains("Loading"), "so does the file");
        assert!(shown.contains("see"));
    }

    #[test]
    fn a_save_that_takes_long_puts_a_spinner_by_the_name_and_only_then() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        open(&mut editor, "a.txt");
        type_x(&mut editor);
        editor.perform(&Action::Scratch(ScratchAction::Save(None)));
        assert!(!screen(&mut editor).contains('⠋'), "not at once");

        editor.apply(Input::Tick(Duration::from_millis(150)));
        assert!(screen(&mut editor).contains("a.txt ⠋"), "after 150 ms");

        answer_save(&mut editor, "a.txt");
        assert!(!screen(&mut editor).contains('⠋'), "the answer ends it");
    }

    #[test]
    fn a_save_that_is_answered_in_time_shows_no_spinner() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        open(&mut editor, "a.txt");
        type_x(&mut editor);
        editor.perform(&Action::Scratch(ScratchAction::Save(None)));
        editor.apply(Input::Tick(Duration::from_millis(100)));
        answer_save(&mut editor, "a.txt");

        editor.apply(Input::Tick(Duration::from_millis(300)));

        assert!(!screen(&mut editor).contains('⠋'));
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
    fn the_way_up_in_a_path_typed_is_left_to_the_frontend() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(places_in("/work"));

        editor.perform(&Action::parse(Scope::Scratch, "open src/../b.txt").unwrap());

        assert_eq!(
            asked_to_read(&mut editor),
            [Box::<Path>::from(Path::new("/work/src/../b.txt"))]
        );
    }

    #[test]
    fn a_path_is_said_relative_to_the_root_when_it_is_in_it() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(places_in("/work"));
        editor.apply(Input::File {
            path: file_path("work/src/a.txt"),
            name: Path::new("/work/src/a.txt").into(),
            bytes: b"abc".as_slice().into(),
            line: None,
        });

        editor.perform(&Action::Scratch(ScratchAction::Save(None)));
        answer_save(&mut editor, "work/src/a.txt");
        assert_eq!(editor.message(), Some("saved src/a.txt"), "in the root");

        editor.apply(Input::Message(Message::Failed(Failure::Read {
            path: Path::new("/home/x/notes.md").into(),
            reason: "gone".into(),
        })));
        assert_eq!(
            editor.message(),
            Some("failed to read ~/notes.md: gone"),
            "in the home"
        );

        editor.apply(Input::Message(Message::Failed(Failure::Write {
            path: Path::new("/etc/hosts").into(),
            reason: "denied".into(),
        })));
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
                path: file_path(name),
                name: Path::new("/").join(name).into(),
                bytes: b"abc".as_slice().into(),
                line: None,
            });
        }

        editor.apply(Input::File {
            path: file_path("a.txt"),
            name: Path::new("/a.txt").into(),
            bytes: b"\xff".as_slice().into(),
            line: None,
        });

        assert!(editor.message().is_some(), "the user is told");
        assert_eq!(
            hidden_paths(&editor.workspace),
            [None, Some(Path::new("/a.txt"))],
            "the unnamed document and the one that was hidden are still there"
        );
    }

    /// What the editor in `/p` answers after `keys` in the list that asks about trust.
    fn answered(keys: &[KeyCode]) -> Option<bool> {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::Start {
            places: Places::new(Path::new("/p"), None),
            is_trusted: false,
        });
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

    #[test]
    fn quit_refuses_and_names_unsaved_shown_hidden_and_unnamed_files() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        // Dirty unnamed buffer
        press(&mut editor, KeyCode::Char('i'));
        press(&mut editor, KeyCode::Char('u'));
        press(&mut editor, KeyCode::Esc);

        // Open hidden file a.rs and dirty it
        editor.apply(Input::File {
            path: file_path("a.rs"),
            name: Path::new("/a.rs").into(),
            bytes: b"clean".as_slice().into(),
            line: None,
        });
        press(&mut editor, KeyCode::Char('i'));
        press(&mut editor, KeyCode::Char('x'));
        press(&mut editor, KeyCode::Esc);

        // Open shown file b.rs and dirty it
        editor.apply(Input::File {
            path: file_path("b.rs"),
            name: Path::new("/b.rs").into(),
            bytes: b"clean".as_slice().into(),
            line: None,
        });
        press(&mut editor, KeyCode::Char('i'));
        press(&mut editor, KeyCode::Char('y'));
        press(&mut editor, KeyCode::Esc);
        editor.drain_outputs().for_each(drop);

        editor.perform(&Action::Editor(EditorAction::Quit));
        let outputs: Vec<_> = editor.drain_outputs().collect();

        assert!(
            !outputs.iter().any(|output| matches!(output, Output::Quit)),
            ":q must refuse to quit while files have unsaved changes"
        );
        let message = editor.message().expect("refusal shows an error message");
        assert!(
            message.contains("b.rs") && message.contains("a.rs") && message.contains("[scratch]"),
            "refusal should name shown, hidden and unnamed unsaved files: {message}"
        );

        editor.perform(&Action::Editor(EditorAction::ForceQuit));
        assert!(
            editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Quit)),
            ":q! discards unsaved changes and quits"
        );
    }

    #[test]
    fn missing_file_keeps_an_already_open_clean_or_dirty_buffer() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        // Open clean file a.txt
        editor.apply(Input::File {
            path: file_path("a.txt"),
            name: Path::new("/a.txt").into(),
            bytes: b"hello".as_slice().into(),
            line: None,
        });
        // Reopening when missing on disk must NOT empty it
        editor.apply(Input::Missing {
            path: file_path("a.txt"),
            name: Path::new("/a.txt").into(),
            line: None,
        });
        assert_eq!(
            editor.scratch.buffer().rope().to_string(),
            "hello",
            "reopening a deleted clean file keeps its text"
        );

        // Make it dirty, then reopen when missing: keeps both edits and clean_rope
        press(&mut editor, KeyCode::Char('i'));
        press(&mut editor, KeyCode::Char('!'));
        press(&mut editor, KeyCode::Esc);
        editor.apply(Input::Missing {
            path: file_path("a.txt"),
            name: Path::new("/a.txt").into(),
            line: None,
        });
        assert_eq!(editor.scratch.buffer().rope().to_string(), "!hello");
        press(&mut editor, KeyCode::Char('u'));
        assert_eq!(
            editor.scratch.buffer().rope().to_string(),
            "hello",
            "reopening a deleted dirty file preserves clean_rope too"
        );

        // Opening a brand-new missing file opens an empty buffer
        editor.apply(Input::Missing {
            path: file_path("brand_new.txt"),
            name: Path::new("/brand_new.txt").into(),
            line: None,
        });
        assert_eq!(editor.scratch.buffer().rope().to_string(), "");
    }

    #[test]
    fn failed_set_config_leaves_scratch_unchanged() {
        use std::num::NonZeroUsize;

        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::File {
            path: file_path("a.txt"),
            name: Path::new("/a.txt").into(),
            bytes: b"\ta".as_slice().into(),
            line: None,
        });
        press(&mut editor, KeyCode::Char('l'));
        let col_before = editor.scratch.cursor_position().unwrap().col;

        let mut bad = Config::default();
        bad.text.tab_width = NonZeroUsize::new(7).unwrap();
        // Create a conflict in the command overlay key table so overlays.set_config fails
        bad.keys.command.normal = de::from_str("g = \"quit\"\n\"g a\" = \"quit\"\n").unwrap();

        assert!(
            editor.try_set_config(&bad).is_err(),
            "command conflict fails"
        );
        assert_eq!(
            editor.scratch.cursor_position().unwrap().col,
            col_before,
            "failed set_config must not mutate scratch"
        );
    }

    #[test]
    fn find_key_conflict_is_rejected_by_set_config() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let mut bad = Config::default();
        bad.keys.find.normal = de::from_str("z = \"quit\"\n\"z a\" = \"quit\"\n").unwrap();

        assert!(
            editor.try_set_config(&bad).is_err(),
            "set_config must validate [keys.find] so opening `/` cannot fail silently later"
        );
    }

    #[test]
    fn set_config_updates_an_open_find_prompt() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::File {
            path: file_path("a.rs"),
            name: Path::new("/a.rs").into(),
            bytes: b"hello world".as_slice().into(),
            line: None,
        });
        press(&mut editor, KeyCode::Char('/'));

        // Rebind 'q' in find insert mode to close_find, then update config while find is open
        let updated = Config::parse("[keys.find.insert]\nq = \"close_find\"\n").unwrap();
        editor.try_set_config(&updated).unwrap();

        // Still in find's insert mode: 'q' must close find rather than typing into the query
        press(&mut editor, KeyCode::Char('q'));
        press(&mut editor, KeyCode::Char('i'));
        press(&mut editor, KeyCode::Char('Z'));
        assert!(
            editor.scratch.buffer().rope().to_string().starts_with('Z'),
            "the open find prompt must receive the new config's keybindings and close on `q`"
        );
    }

    #[test]
    fn renaming_shown_file_closes_stale_diagnostics_overlay() {
        use crate::diagnostics::{Diagnostic, Position, Severity, Unit};

        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        editor.apply(Input::File {
            path: file_path("a.rs"),
            name: Path::new("/a.rs").into(),
            bytes: b"fn main() {}\n".as_slice().into(),
            line: None,
        });
        editor.apply(Input::Diagnostics {
            path: file_path("a.rs"),
            server: "ra".into(),
            version: None,
            unit: Unit::Utf8,
            items: Box::from([Diagnostic {
                start: Position { line: 0, column: 0 },
                end: Position { line: 0, column: 2 },
                severity: Severity::Error,
                message: "boom".into(),
                source: None,
                code: None,
            }]),
        });
        editor.perform(&Action::Editor(EditorAction::OpenFileDiagnostics));
        assert!(
            editor.overlays.diagnostics_mut().is_some(),
            "diagnostics overlay is open"
        );

        editor.apply(Input::Renamed {
            from: file_path("a.rs"),
            to: file_path("b.rs"),
        });

        assert!(
            editor.overlays.diagnostics_mut().is_none(),
            "renaming the shown file must close the stale diagnostics overlay"
        );
    }
}
