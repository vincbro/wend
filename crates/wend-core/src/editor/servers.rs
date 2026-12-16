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

impl Editor {
    pub(super) fn open_servers(&mut self) {
        self.overlays.open_servers(&mut self.outputs);
        self.list_servers();
    }

    /// Makes the list say what the servers are doing now, if it is open.
    pub(super) fn list_servers(&mut self) {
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
