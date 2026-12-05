//! Going to what the language servers find wrong with the file shown, and reading it.

use std::{fmt::Write, ops::Range};

use super::{Editor, MessageKind};
use crate::{
    diagnostics::{Item, Ranges, Severity},
    input::action::ScratchAction,
    overlay::{Entry, Listed},
    text_box::annotations,
};

/// One diagnostic of the file shown, and where it is in the text.
struct Problem<'a> {
    range: Range<usize>,
    item: &'a Item,
}

impl Editor {
    /// What is wrong with the file shown, in the order of the text, the worst first of those
    /// that start together. The edits made so far have to be followed first.
    fn problems(&self) -> Vec<Problem<'_>> {
        let Some(path) = self.workspace.shown_path() else {
            return Vec::new();
        };
        let mut problems: Vec<_> = self
            .diagnostics
            .reports(path)
            .iter()
            .filter_map(|report| match report.ranges() {
                Ranges::Placed(ranges) => Some(ranges.iter().zip(report.items())),
                Ranges::Sent { .. } | Ranges::Lost => None,
            })
            .flatten()
            .map(|(range, item)| Problem {
                range: range.clone(),
                item,
            })
            .collect();
        problems.sort_by_key(|problem| {
            (
                problem.range.start,
                annotations::rank(problem.item.severity),
            )
        });
        problems
    }

    /// Hands the scratch everything that is wrong with the file shown.
    pub(super) fn annotate(&mut self) {
        let Some(path) = self.workspace.shown_path() else {
            return;
        };
        self.annotations.clear();
        for report in self.diagnostics.reports(path) {
            let Ranges::Placed(ranges) = report.ranges() else {
                continue;
            };
            for (range, item) in ranges.iter().zip(report.items()) {
                let annotation = self.annotations.add(range.clone(), item.severity);
                annotation.message.push_str(&item.message);
                write_source(&mut annotation.source, item);
            }
        }
        self.scratch.set_annotations(&mut self.annotations);
    }

    /// Selects the diagnostic `action` goes to, or says there is none.
    pub(super) fn go_to_diagnostic(&mut self, action: &ScratchAction) {
        self.sync_documents();
        let at = self.scratch.first_selected();
        let problems = self.problems();
        let mut starts = problems.iter().map(|problem| problem.range.start);
        let (start, none) = match action {
            ScratchAction::NextDiagnostic => (
                starts.find(|&start| start > at.start && start >= at.end),
                "no diagnostic after the cursor",
            ),
            ScratchAction::PreviousDiagnostic => (
                starts.rfind(|&start| start < at.start),
                "no diagnostic before the cursor",
            ),
            ScratchAction::FirstDiagnostic => (starts.next(), "no diagnostics in this file"),
            ScratchAction::LastDiagnostic => (starts.next_back(), "no diagnostics in this file"),
            ScratchAction::Save(_) => return,
        };
        // The first of those that start there is the worst, and the box says them all
        let range = problems
            .iter()
            .find(|problem| Some(problem.range.start) == start)
            .map(|problem| problem.range.clone());
        drop(problems);
        match range {
            Some(range) => self.scratch.select_range(&range),
            None => self.notifications.push(MessageKind::Info, none),
        }
    }

    /// Opens the window for the diagnostics of the cursor's line, or of the whole file when
    /// `is_line` is false. Says so instead when there are none.
    pub(super) fn open_diagnostics(&mut self, is_line: bool) {
        self.sync_documents();
        let (cursor_line, _) = self.scratch.cursor_line_column();
        let listed = if is_line {
            Listed::Line(cursor_line - 1)
        } else {
            Listed::File
        };
        let (text, entries) = self.list_of(listed);
        if entries.is_empty() {
            let none = if is_line {
                "no diagnostics on this line"
            } else {
                "no diagnostics in this file"
            };
            self.notifications.push(MessageKind::Info, none);
            return;
        }
        // The list of a file opens on the first at or after the cursor
        let at = self.scratch.first_selected().start;
        let next = entries.iter().position(|entry| entry.range.start >= at);
        self.overlays.open_diagnostics(listed);
        if let Some(window) = self.overlays.diagnostics_mut() {
            window.list(&text, entries);
            window.go_to_entry(next.filter(|_| !is_line).unwrap_or_default());
        }
    }

    /// Makes the window say what the servers say now, if it is open.
    pub(super) fn refresh_diagnostics(&mut self) {
        let Some(listed) = self
            .overlays
            .diagnostics_mut()
            .map(|window| window.listed())
        else {
            return;
        };
        self.sync_documents();
        let (text, entries) = self.list_of(listed);
        if let Some(window) = self.overlays.diagnostics_mut() {
            window.list(&text, entries);
        }
    }

    /// Selects what was picked in the window.
    pub(super) fn show_picked_diagnostic(&mut self) {
        if let Some(range) = self.overlays.take_picked_diagnostic() {
            self.scratch.select_range(&range);
        }
    }

    /// The text of the window for `listed`, and where each diagnostic is in it.
    fn list_of(&self, listed: Listed) -> (String, Vec<Entry>) {
        let rope = self.scratch.buffer().rope();
        let mut text = String::new();
        let mut entries = Vec::new();
        let mut lines = 0;
        for problem in self.problems() {
            let Range { start, end } = problem.range;
            let first = rope.line_of_byte(start);
            if let Listed::Line(line) = listed
                && !(first..=rope.line_of_byte(end)).contains(&line)
            {
                continue;
            }
            if !entries.is_empty() {
                text.push('\n');
            }
            entries.push(Entry {
                line: lines,
                range: problem.range.clone(),
            });
            if listed == Listed::File {
                let column = rope
                    .byte_slice(rope.byte_of_line(first)..start)
                    .graphemes()
                    .count();
                write!(text, "{}:{}  ", first + 1, column + 1)
                    .expect("writing to a string can't fail");
            }
            let message = message(problem.item, self.config.diagnostics.show_source);
            let mut parts = message.lines();
            let word = word(problem.item.severity);
            write!(text, "{word}: {}", parts.next().unwrap_or_default())
                .expect("writing to a string can't fail");
            lines += 1;
            for part in parts {
                write!(text, "\n  {part}").expect("writing to a string can't fail");
                lines += 1;
            }
        }
        (text, entries)
    }
}

/// What `item` says, with who found it and the code it has when `show_source` is true.
fn message(item: &Item, show_source: bool) -> String {
    let mut text = item.message.to_string();
    if show_source && (item.source.is_some() || item.code.is_some()) {
        text.push_str(" (");
        write_source(&mut text, item);
        text.push(')');
    }
    text
}

/// Adds who found `item` and the code it has to `out`, a space between the two.
fn write_source(out: &mut String, item: &Item) {
    let parts = [&item.source, &item.code].into_iter().flatten();
    for (at, part) in parts.enumerate() {
        if at > 0 {
            out.push(' ');
        }
        out.push_str(part);
    }
}

fn word(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Information => "info",
        Severity::Hint => "hint",
    }
}
