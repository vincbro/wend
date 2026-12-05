//! Going to what the language servers find wrong with the file shown, and reading it.

use std::{fmt::Write, ops::Range};

use super::{Editor, MessageKind};
use crate::{
    diagnostics::{Item, Ranges, Severity},
    input::action::ScratchAction,
    overlay::{Entry, Listed},
    scratch::Note,
};

/// A diagnostic as a jump says it: where it is, what kind of message it is and its words.
type Said = (Range<usize>, MessageKind, String);

/// A diagnostic that may be written after its line: the line, how bad it is, and where it is
/// among the reports of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Candidate {
    line: usize,
    rank: u8,
    report: usize,
    item: usize,
}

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
        problems.sort_by_key(|problem| (problem.range.start, rank(problem.item.severity)));
        problems
    }

    /// Gives the scratch what to write after each line of the file shown: the worst of what is
    /// on it, and how many more there are.
    pub(super) fn note_diagnostics(&mut self) {
        let Some(path) = self.workspace.shown_path() else {
            return;
        };
        let settings = &self.config.diagnostics;
        let rope = self.scratch.buffer().rope();
        let reports = self.diagnostics.reports(path);
        self.candidates.clear();
        for (report, said) in reports.iter().enumerate() {
            let Ranges::Placed(ranges) = said.ranges() else {
                continue;
            };
            let shown = ranges
                .iter()
                .zip(said.items())
                .enumerate()
                .filter(|(_, (_, found))| settings.inline.shows(found.severity));
            self.candidates
                .extend(shown.map(|(item, (range, found))| Candidate {
                    line: rope.line_of_byte(range.start),
                    rank: rank(found.severity),
                    report,
                    item,
                }));
        }
        self.candidates.sort_unstable();
        let mut count = 0;
        for on_line in self
            .candidates
            .chunk_by(|left, right| left.line == right.line)
        {
            let worst = on_line[0];
            let item = &reports[worst.report].items()[worst.item];
            if count == self.notes.len() {
                self.notes.push(Note {
                    line: 0,
                    severity: item.severity,
                    text: String::new(),
                });
            }
            let note = &mut self.notes[count];
            count += 1;
            (note.line, note.severity) = (worst.line, item.severity);
            let text = &mut note.text;
            text.clear();
            text.push_str(&settings.marker);
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(item.message.lines().next().unwrap_or_default());
            if settings.show_source {
                write_source(text, item);
            }
            if settings.show_count && on_line.len() > 1 {
                write!(text, " (+{})", on_line.len() - 1).expect("writing to a string can't fail");
            }
        }
        self.notes.truncate(count);
        self.scratch.set_notes(&mut self.notes);
    }

    /// Selects the diagnostic `action` goes to and says what it is, or says there is none.
    pub(super) fn go_to_diagnostic(&mut self, action: &ScratchAction) {
        self.sync_documents();
        let (there, none) = self.jump_of(action);
        let Some((range, ..)) = there.first().cloned() else {
            self.notifications.push(MessageKind::Info, none);
            return;
        };
        // The worst last, so it is the one on top
        for (_, kind, text) in there.iter().rev() {
            self.notifications.push(*kind, text);
        }
        self.scratch.select_range(&range);
    }

    /// The diagnostics that start where `action` goes, the worst first, and what to say when
    /// there are none.
    fn jump_of(&self, action: &ScratchAction) -> (Vec<Said>, &'static str) {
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
            ScratchAction::Save(_) => (None, ""),
        };
        let there = problems
            .iter()
            .filter(|problem| Some(problem.range.start) == start)
            .map(|problem| {
                let item = problem.item;
                (
                    problem.range.clone(),
                    kind(item.severity),
                    message(item, self.config.diagnostics.show_source),
                )
            })
            .collect();
        (there, none)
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
    if show_source {
        write_source(&mut text, item);
    }
    text
}

/// Adds who found `item` and the code it has to `out`, when it says either.
fn write_source(out: &mut String, item: &Item) {
    let mut between = " (";
    for part in [&item.source, &item.code].into_iter().flatten() {
        out.push_str(between);
        out.push_str(part);
        between = " ";
    }
    if between == " " {
        out.push(')');
    }
}

/// How bad a severity is, the worst the lowest.
fn rank(severity: Severity) -> u8 {
    match severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Information => 2,
        Severity::Hint => 3,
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

fn kind(severity: Severity) -> MessageKind {
    match severity {
        Severity::Error => MessageKind::Error,
        Severity::Warning => MessageKind::Warning,
        Severity::Information | Severity::Hint => MessageKind::Info,
    }
}
