//! What the editor does with what it hears of the language servers, and the list of them.

use std::{collections::BTreeMap, fmt::Write};

use super::Editor;
use crate::{
    FilePath,
    server::{ServerKey, ServerState},
};

/// The server called `name` that the file at `path` is told to, with what it is doing: the one
/// of the deepest root that holds the file.
pub(super) fn of_file<'a>(
    servers: &'a BTreeMap<ServerKey, ServerState>,
    name: &str,
    path: &FilePath,
) -> Option<(&'a str, &'a ServerState)> {
    servers
        .iter()
        .filter(|(key, _)| &*key.name == name && path.as_path().starts_with(&key.root))
        .max_by_key(|(key, _)| key.root.as_os_str().len())
        .map(|(key, state)| (&*key.name, state))
}

/// The mark the status bar and the list show for a state.
pub(super) fn mark(state: &ServerState) -> &'static str {
    match state {
        ServerState::Starting | ServerState::Busy { .. } => "◌",
        ServerState::Ready => "●",
        ServerState::Failed { .. } => "✖",
        ServerState::Untrusted => "○",
    }
}

/// Whether a server in `state` is at work, so there is something to wait for.
pub(super) fn is_working(state: &ServerState) -> bool {
    match state {
        ServerState::Starting | ServerState::Busy { .. } => true,
        ServerState::Ready | ServerState::Failed { .. } | ServerState::Untrusted => false,
    }
}

/// The task a server that was `before` is at in `now`, none when it isn't at one or was at it
/// already.
pub(super) fn new_task<'a>(before: Option<&ServerState>, now: &'a ServerState) -> Option<&'a str> {
    let ServerState::Busy { task, .. } = now else {
        return None;
    };
    if let Some(ServerState::Busy { task: previous, .. }) = before
        && previous == task
    {
        return None;
    }
    Some(one_line(task))
}

impl Editor {
    pub(super) fn open_servers(&mut self) {
        self.overlays.open_servers(&mut self.outputs);
        self.list_servers();
    }

    pub(super) fn list_servers_if_stale(&mut self) {
        if self.is_server_list_stale {
            self.list_servers();
        }
    }

    /// Makes the list say what the servers are doing now, if it is open.
    fn list_servers(&mut self) {
        self.is_server_list_stale = false;
        let Some(window) = self.overlays.servers_mut() else {
            return;
        };
        let mut text = String::new();
        for (key, state) in &self.servers {
            let servers = &self.servers;
            let counts = self
                .diagnostics
                .counts_of(&key.name, |path| super::was_of(servers, key, path));
            // One line each, since the line picked says which server it is
            if !text.is_empty() {
                text.push('\n');
            }
            let root = self.places.shown(&key.root);
            let (mark, name) = (mark(state), &key.name);
            write!(text, "{mark} {name}  {root}  ").expect("writing to a string can't fail");
            write_state(&mut text, state);
            write!(text, "  E{} W{}", counts.errors, counts.warnings)
                .expect("writing to a string can't fail");
        }
        window.list(&text, self.servers.keys().cloned());
    }

    /// Shows the log that was picked in the list, if one was.
    pub(super) fn show_picked_log(&mut self) {
        let Some(window) = self.overlays.servers_mut() else {
            return;
        };
        let Some(key) = window.take_wanted() else {
            return;
        };
        let mut text = String::new();
        self.server_logs.write(&key, &mut text);
        self.overlays.open_server_log(key, &text);
    }

    pub(super) fn take_server_log(&mut self, key: &ServerKey, text: &str) {
        let is_shown = self
            .overlays
            .server_log_mut()
            .is_some_and(|window| window.is_of(key));
        if !is_shown {
            self.server_logs.add(key, text);
            return;
        }
        let mut capped = String::new();
        let count = self.server_logs.add_and_write(key, text, &mut capped);
        if count == 0 {
            return;
        }
        let Some(window) = self.overlays.server_log_mut() else {
            return;
        };
        if window.append(key, &capped, count) {
            self.server_logs.write(key, &mut capped);
            window.fill(key.clone(), &capped);
        }
    }
}

/// Writes `state` in words, on one line whatever the server says.
fn write_state(out: &mut String, state: &ServerState) {
    let result = match state {
        ServerState::Starting => write!(out, "starting"),
        ServerState::Ready => write!(out, "ready"),
        ServerState::Busy {
            task,
            percent: Some(percent),
        } => write!(out, "{} {percent}%", one_line(task)),
        ServerState::Busy {
            task,
            percent: None,
        } => write!(out, "{}", one_line(task)),
        ServerState::Untrusted => write!(out, "untrusted"),
        ServerState::Failed { reason } => write!(out, "failed: {}", one_line(reason)),
    };
    result.expect("writing to a string can't fail");
}

fn one_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use wend_term::frame::Area;

    use super::*;
    use crate::{
        config::Config,
        diagnostics::{Diagnostic, Position, Severity, Unit},
        input::{
            Input,
            action::{Action, EditorAction},
            key::{Key, KeyCode},
        },
        probe,
    };

    fn server(root: &str) -> Input {
        Input::Server {
            key: ServerKey {
                name: "ra".into(),
                root: Path::new(root).into(),
            },
            state: ServerState::Ready,
        }
    }

    fn log(root: &str, text: &str) -> Input {
        Input::ServerLog {
            key: ServerKey {
                name: "ra".into(),
                root: Path::new(root).into(),
            },
            text: text.into(),
        }
    }

    /// An editor with the list open on one server, of `/b`.
    fn listing() -> Editor {
        let mut editor = Editor::new(Area::new(100, 30), &probe::still(Config::default())).unwrap();
        editor.apply(server("/b"));
        editor.apply(Input::Action(Action::Editor(EditorAction::OpenServers)));
        editor
    }

    fn screen(editor: &mut Editor) -> String {
        let frame = editor.frame();
        let mut text = String::new();
        for row in 0..frame.area().rows {
            for cell in frame.row(row) {
                text.push_str(cell.grapheme.as_str_sanitize());
            }
            text.push('\n');
        }
        text
    }

    /// One error in the file at `file`.
    fn found(file: &str) -> Input {
        Input::Diagnostics {
            path: FilePath::new(Path::new(file)).unwrap(),
            server: "ra".into(),
            version: None,
            unit: Unit::Utf8,
            items: Box::new([Diagnostic {
                start: Position { line: 0, column: 0 },
                end: Position { line: 0, column: 1 },
                severity: Severity::Error,
                message: "m".into(),
                source: None,
                code: None,
            }]),
        }
    }

    #[test]
    fn the_list_counts_what_a_running_server_found() {
        let mut editor = listing();

        editor.apply(found("/b/one.rs"));

        assert!(screen(&mut editor).contains("E1 W0"));
    }

    #[test]
    fn the_list_counts_what_arrived_in_a_batch() {
        let mut editor = listing();
        assert!(
            screen(&mut editor).contains("E0 W0"),
            "nothing is wrong yet"
        );

        editor.apply_batch(&mut vec![found("/b/one.rs"), found("/b/two.rs")]);

        assert!(screen(&mut editor).contains("E2 W0"), "one in each file");
    }

    #[test]
    fn a_pick_is_of_the_list_as_it_is_after_the_inputs_before_it() {
        let mut editor = listing();
        editor.apply(log("/a", "the log of a\n"));
        editor.apply(log("/b", "the log of b\n"));

        // `/a` sorts ahead of `/b`, so it takes the line the cursor is on
        editor.apply_batch(&mut vec![
            server("/a"),
            Input::Key(Key::new(KeyCode::Enter)),
        ]);

        assert!(screen(&mut editor).contains("the log of a"));
    }
}
