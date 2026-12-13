use std::collections::{BTreeMap, VecDeque};

use crate::server::ServerKey;

#[cfg(test)]
mod fuzz;

/// The most lines kept of one server.
pub(super) const MAX_LINES: usize = 4000;

/// The most bytes kept of one line, so that one a server never ends doesn't fill the memory.
const MAX_LINE: usize = 4096;

/// The newest lines each language server wrote to its log, in memory.
///
/// After every public call no server has more than `MAX_LINES` lines and no line is longer than
/// `MAX_LINE` bytes. `check_invariants` checks it.
#[derive(Debug, Default)]
pub(super) struct ServerLogs {
    lines: BTreeMap<ServerKey, VecDeque<Box<str>>>,
}

impl ServerLogs {
    /// Adds the lines of `text` to the log of `key`, dropping the oldest past the most kept.
    pub(super) fn add(&mut self, key: &ServerKey, text: &str) {
        self.push_lines(key, text, None);
    }

    /// Adds the lines of `text` to the log of `key` and replaces the contents of `out` with the
    /// truncated lines that were added (each ending in `\n`). Returns how many lines were added.
    pub(super) fn add_and_write(&mut self, key: &ServerKey, text: &str, out: &mut String) -> usize {
        out.clear();
        self.push_lines(key, text, Some(out))
    }

    fn push_lines(&mut self, key: &ServerKey, text: &str, mut out: Option<&mut String>) -> usize {
        if !self.lines.contains_key(key) {
            self.lines.insert(key.clone(), VecDeque::new());
        }
        let lines = self.lines.get_mut(key).expect("it was just added");
        let mut count = 0;
        for line in text.lines() {
            if lines.len() == MAX_LINES {
                lines.pop_front();
            }
            let capped = cut(line);
            if let Some(buffer) = out.as_deref_mut() {
                buffer.push_str(capped);
                buffer.push('\n');
            }
            lines.push_back(capped.into());
            count += 1;
        }
        self.check_invariants();
        count
    }

    /// Replaces the contents of `out` with the log of `key`, a line break after each line.
    pub(super) fn write(&self, key: &ServerKey, out: &mut String) {
        out.clear();
        for line in self.lines.get(key).into_iter().flatten() {
            out.push_str(line);
            out.push('\n');
        }
    }

    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            self.lines.values().all(|lines| lines.len() <= MAX_LINES),
            "add drops the oldest line before it adds one to a full log"
        );
        assert!(
            self.lines
                .values()
                .flatten()
                .all(|line| line.len() <= MAX_LINE),
            "add cuts every line to at most MAX_LINE bytes"
        );
    }
}

/// `line` up to the most bytes kept of one, without splitting a character.
fn cut(line: &str) -> &str {
    let mut end = line.len().min(MAX_LINE);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn key() -> ServerKey {
        ServerKey {
            name: "ra".into(),
            root: Path::new("/p").into(),
        }
    }

    fn written(logs: &ServerLogs) -> String {
        let mut out = String::new();
        logs.write(&key(), &mut out);
        out
    }

    #[test]
    fn the_oldest_lines_go_once_a_log_is_full() {
        let mut logs = ServerLogs::default();
        logs.add(&key(), "first\n");
        logs.add(&key(), &"x\n".repeat(MAX_LINES));

        assert_eq!(written(&logs), "x\n".repeat(MAX_LINES));
    }

    #[test]
    fn a_line_too_long_is_cut_at_a_character() {
        let mut logs = ServerLogs::default();
        logs.add(&key(), &format!("a{}", "é".repeat(MAX_LINE)));

        assert_eq!(
            written(&logs).len(),
            MAX_LINE,
            "a, whole é, and a line break"
        );
    }
}
