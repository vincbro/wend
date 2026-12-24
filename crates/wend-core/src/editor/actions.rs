//! What the language server can do about the selection: asking, listing it with a preview of what
//! each would change, and doing the one picked.

use wend_term::theme::Tag;
use wend_text::{Mode, text::Paint};

use super::{
    Editor, MessageKind,
    docs::{Request, Wants},
};
use crate::{
    FilePath, actions,
    actions::{ActionsAnswer, Change, CodeAction},
    output::Output,
};

/// What a preview says of an action that can't be done here, after why.
const BEYOND: &str = "wend can't do this one yet";

/// What was offered, and the text it was offered for.
///
/// It is kept until the next request, so that a pick still has what it picks from when the
/// window has closed, and only ever used against the version it was made for.
#[derive(Debug)]
pub(super) struct Offered {
    path: FilePath,
    version: u64,
    actions: Box<[CodeAction]>,
}

/// The character that stands for what an action does at the start of its row, and its color.
fn glyph_of(action: &CodeAction) -> (char, Tag) {
    match &action.change {
        Change::Beyond(_) => ('x', Tag::Comment),
        Change::Edits(_) if action.is_preferred => ('*', Tag::String),
        Change::Edits(_) => match action.kind.as_deref() {
            Some(kind) if kind.starts_with("quickfix") => ('!', Tag::Function),
            Some(kind) if kind.starts_with("refactor") => ('r', Tag::TypeName),
            Some(kind) if kind.starts_with("source") => ('s', Tag::Keyword),
            _ => ('.', Tag::Variable),
        },
    }
}

impl Editor {
    /// Asks the frontend what the language server can do about the selection, which opens the
    /// window that lists it once the answer comes.
    pub(super) fn ask_for_actions(&mut self) {
        self.close_overlays();
        self.offered = None;
        // The server is told of the text as it is now before it is asked about it
        self.sync_documents();
        let Some(place) = self.cursor_place() else {
            self.overlays
                .notifications_mut()
                .push(MessageKind::Info, "no language server for this file");
            return;
        };
        let range = self.scratch.selected_range();
        let problems = self.problems_in(&range);
        let (path, version) = (place.path.clone(), place.version);
        let id = self.begin_request(place, Wants::Actions);
        self.outputs.push(Output::CodeActions {
            id,
            path,
            version,
            range,
            problems,
        });
    }

    /// Lists the answer to request `id`, unless it is no longer wanted: a newer request was made,
    /// or the user has gone on to something else.
    pub(super) fn take_actions(&mut self, id: u64, answer: ActionsAnswer) {
        let Some(Request {
            place,
            wants: Wants::Actions,
        }) = self.finish_request(id)
        else {
            return;
        };
        self.drop_docs();
        let is_wanted = !self.overlays.is_open()
            && self.mode() != Mode::Insert
            && self.cursor_place().as_ref() == Some(&place);
        if !is_wanted {
            return;
        }
        let said = match answer {
            ActionsAnswer::Actions(actions) => {
                self.list_actions(place.path, place.version, actions);
                return;
            }
            ActionsAnswer::Nothing => "no code actions here".into(),
            ActionsAnswer::Unavailable(why) => why,
        };
        self.overlays
            .notifications_mut()
            .push(MessageKind::Info, &said);
    }

    /// Opens the window with `actions`, the ones the server prefers first.
    fn list_actions(&mut self, path: FilePath, version: u64, actions: Box<[CodeAction]>) {
        let mut actions = actions.into_vec();
        // Stable, so the server's own order holds among the ones it prefers and the ones it doesn't
        actions.sort_by_key(|action| !action.is_preferred);
        let rope = self.scratch.buffer().rope();
        let mut titles = String::new();
        let mut paints = Vec::new();
        let mut previews = Vec::with_capacity(actions.len());
        for (at, action) in actions.iter().enumerate() {
            if at > 0 {
                titles.push('\n');
            }
            // A title is one line, so the line of the list is the number of the action
            let (glyph, highlight) = glyph_of(action);
            let from = titles.len();
            titles.push(glyph);
            paints.push(Paint {
                range: from..titles.len(),
                tag: highlight,
            });
            titles.push(' ');
            titles.extend(
                action
                    .title
                    .chars()
                    .map(|c| if c == '\n' { ' ' } else { c }),
            );
            // What sort of action it is, after the title
            if let Some(kind) = action.kind.as_deref() {
                titles.push_str("  ");
                let from = titles.len();
                titles.push_str(kind);
                // A kind of nothing has nothing to paint
                let is_painted = titles.len() > from;
                paints.extend(is_painted.then_some(Paint {
                    range: from..titles.len(),
                    tag: Tag::Comment,
                }));
            }
            previews.push(match &action.change {
                Change::Edits(edits) => actions::preview(edits, rope).into(),
                Change::Beyond(why) => format!("{BEYOND}: {why}").into(),
            });
        }
        self.overlays.open_actions(&mut self.outputs);
        if let Some(window) = self.overlays.actions_mut() {
            window.fill(&titles, &paints, previews.into());
        }
        self.offered = Some(Offered {
            path,
            version,
            actions: actions.into(),
        });
    }

    /// Does the action that was picked in the window, if one was.
    pub(super) fn do_picked_action(&mut self) {
        let Some(at) = self.overlays.take_picked_action() else {
            return;
        };
        let Some(offered) = self.offered.take() else {
            return;
        };
        let Some(action) = offered.actions.get(at) else {
            return;
        };
        let is_current = self.workspace.shown_path() == Some(&offered.path)
            && self.scratch.buffer().version() == offered.version;
        let failure = match &action.change {
            _ if !is_current => Some("the text changed since, ask again".into()),
            Change::Beyond(why) => Some(format!("{BEYOND}: {why}")),
            Change::Edits(edits) => {
                let refused = actions::check_edits(edits, self.scratch.buffer().rope());
                if refused.is_none() {
                    self.scratch.apply_edits(edits);
                }
                refused.map(|why| format!("the server's edits can't be made: {why}"))
            }
        };
        if let Some(failure) = failure {
            self.overlays
                .notifications_mut()
                .push(MessageKind::Error, &failure);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{ops::Range, path::Path};

    use wend_term::frame::Area;
    use wend_text::text::TextEdit;

    use super::*;
    use crate::{
        FilePath,
        actions::ActionsAnswer,
        config::Config,
        input::{
            Input,
            key::{Key, KeyCode},
        },
        probe,
    };

    fn editor() -> Editor {
        let mut editor = Editor::new(Area::new(80, 24), &probe::still(Config::default())).unwrap();
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        editor.apply(Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: Box::from(&b"one two\nthree\n"[..]),
            line: None,
        });
        drop(editor.drain_outputs());
        editor
    }

    fn press(editor: &mut Editor, keys: &str) {
        for c in keys.chars() {
            editor.apply(Input::Key(Key::new(KeyCode::Char(c))));
        }
    }

    fn enter(editor: &mut Editor) {
        editor.apply(Input::Key(Key::new(KeyCode::Enter)));
    }

    /// Presses `<leader>a` and gives what it asked with.
    fn ask(editor: &mut Editor) -> (u64, Range<usize>) {
        drop(editor.drain_outputs());
        press(editor, " a");
        let asked = editor.drain_outputs().find_map(|output| match output {
            Output::CodeActions { id, range, .. } => Some((id, range)),
            _ => None,
        });
        asked.expect("`<leader>a` asks")
    }

    fn action(title: &str, edits: &[(Range<usize>, &str)]) -> CodeAction {
        let edits = edits
            .iter()
            .map(|(range, text)| TextEdit {
                range: range.clone(),
                text: (*text).into(),
            })
            .collect();
        CodeAction {
            title: title.into(),
            kind: None,
            is_preferred: false,
            change: Change::Edits(edits),
        }
    }

    fn offer(editor: &mut Editor, id: u64, actions: Vec<CodeAction>) {
        let answer = ActionsAnswer::Actions(actions.into());
        editor.apply(Input::CodeActions { id, answer });
    }

    fn text(editor: &Editor) -> String {
        editor.scratch.buffer().rope().to_string()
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
    fn the_cursor_is_asked_about_with_what_is_wrong_there() {
        let mut editor = editor();
        let (_, range) = ask(&mut editor);
        assert_eq!(range, 0..1, "the character under the cursor");
    }

    #[test]
    fn the_actions_are_listed_with_a_preview_of_the_one_the_cursor_is_on() {
        let mut editor = editor();
        let (id, _) = ask(&mut editor);
        offer(
            &mut editor,
            id,
            vec![
                action("Shout it", &[(0..3, "ONE")]),
                action("Drop the line", &[(8..14, "")]),
            ],
        );

        let shown = screen(&mut editor);
        assert!(shown.contains("Shout it"), "{shown}");
        assert!(shown.contains("Drop the line"), "{shown}");
        assert!(
            shown.contains("-one two") && shown.contains("+ONE two"),
            "{shown}"
        );

        press(&mut editor, "j");
        let shown = screen(&mut editor);
        assert!(
            shown.contains("-three"),
            "the preview follows the cursor: {shown}"
        );
        assert!(!shown.contains("+ONE two"), "{shown}");
    }

    #[test]
    fn picking_an_action_makes_its_edits_and_closes_the_window() {
        let mut editor = editor();
        let (id, _) = ask(&mut editor);
        offer(
            &mut editor,
            id,
            vec![action("Shout it", &[(4..7, "TWO"), (0..3, "ONE")])],
        );

        enter(&mut editor);

        assert_eq!(text(&editor), "ONE TWO\nthree\n");
        assert!(!editor.overlays.is_open(), "the window is closed");
        assert_eq!(editor.message(), None, "nothing went wrong");
    }

    #[test]
    fn the_server_prefers_goes_first() {
        let mut editor = editor();
        let (id, _) = ask(&mut editor);
        let mut preferred = action("Best", &[(0..1, "O")]);
        preferred.is_preferred = true;
        offer(
            &mut editor,
            id,
            vec![action("Other", &[(0..1, "X")]), preferred],
        );

        enter(&mut editor);

        assert_eq!(
            text(&editor),
            "One two\nthree\n",
            "the preferred one was on the first line"
        );
    }

    #[test]
    fn an_action_that_can_not_be_done_says_why_and_changes_nothing() {
        let mut editor = editor();
        let (id, _) = ask(&mut editor);
        let beyond = CodeAction {
            title: "Rename".into(),
            kind: None,
            is_preferred: false,
            change: Change::Beyond("it changes other files".into()),
        };
        offer(&mut editor, id, vec![beyond]);
        assert!(
            screen(&mut editor).contains("it changes other files"),
            "the preview says why"
        );

        enter(&mut editor);

        assert_eq!(text(&editor), "one two\nthree\n");
        assert!(
            editor
                .message()
                .is_some_and(|said| said.contains("it changes other files"))
        );
    }

    #[test]
    fn an_answer_to_an_older_request_is_dropped() {
        let mut editor = editor();
        let (old, _) = ask(&mut editor);
        let (new, _) = ask(&mut editor);
        assert_ne!(old, new, "ids are not used again");

        offer(&mut editor, old, vec![action("Old", &[(0..1, "X")])]);

        assert!(!editor.overlays.is_open(), "nobody wants it");
    }

    #[test]
    fn an_answer_for_a_place_the_cursor_left_is_dropped() {
        let mut editor = editor();
        let (id, _) = ask(&mut editor);
        press(&mut editor, "l");

        offer(&mut editor, id, vec![action("Late", &[(0..1, "X")])]);

        assert!(!editor.overlays.is_open());
        assert_eq!(text(&editor), "one two\nthree\n");
    }

    #[test]
    fn an_answer_of_nothing_or_of_why_not_is_said() {
        let mut editor = editor();
        let (id, _) = ask(&mut editor);
        editor.apply(Input::CodeActions {
            id,
            answer: ActionsAnswer::Nothing,
        });
        assert_eq!(editor.message(), Some("no code actions here"));

        let (id, _) = ask(&mut editor);
        editor.apply(Input::CodeActions {
            id,
            answer: ActionsAnswer::Unavailable("ra is still starting".into()),
        });
        assert_eq!(editor.message(), Some("ra is still starting"));
    }

    #[test]
    fn edits_that_overlap_are_refused_whole() {
        let mut editor = editor();
        let (id, _) = ask(&mut editor);
        offer(
            &mut editor,
            id,
            vec![action("Broken", &[(0..4, "x"), (2..6, "y")])],
        );

        enter(&mut editor);

        assert_eq!(
            text(&editor),
            "one two\nthree\n",
            "not one of them was made"
        );
        assert!(
            editor
                .message()
                .is_some_and(|said| said.contains("same text"))
        );
    }

    #[test]
    fn the_cursor_follows_the_edits_an_action_makes() {
        let mut editor = editor();
        press(&mut editor, "w");
        let before = editor.scratch.head();
        let (id, _) = ask(&mut editor);
        offer(&mut editor, id, vec![action("Longer", &[(0..0, "abc ")])]);

        enter(&mut editor);

        assert_eq!(
            editor.scratch.head(),
            before + 4,
            "it stays on the same text"
        );
    }
}
