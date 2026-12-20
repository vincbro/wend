//! Going to what the language servers find wrong with the file shown, and reading it.

use std::{fmt::Write, ops::Range};

use super::{Editor, MessageKind};
use crate::{
    actions,
    diagnostics::{Item, Ranges, Severity},
    input::action::ScratchAction,
    overlay::Entry,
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

    /// What is wrong at `range`, or touching it, for a language server to see what the user is
    /// looking at.
    pub(super) fn problems_in(&self, range: &Range<usize>) -> Box<[actions::Problem]> {
        self.problems()
            .into_iter()
            .filter_map(|problem| {
                (problem.range.start <= range.end && range.start <= problem.range.end).then(|| {
                    actions::Problem {
                        range: problem.range,
                        severity: problem.item.severity,
                        message: problem.item.message.clone(),
                        source: problem.item.source.clone(),
                        code: problem.item.code.clone(),
                    }
                })
            })
            .collect()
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
            None => self
                .overlays
                .notifications_mut()
                .push(MessageKind::Info, none),
        }
    }

    /// Gives the keys to the box of what is wrong at the cursor or on its line, or says there
    /// is nothing.
    pub(super) fn focus_diagnostics(&mut self) {
        // A command typed or bound may come before the marks of the edits made so far
        self.sync_documents();
        self.mark_diagnostics();
        if !self
            .overlays
            .open_hover(&mut self.scratch, &mut self.outputs)
        {
            self.overlays
                .notifications_mut()
                .push(MessageKind::Info, "no diagnostics on this line");
        }
    }

    /// Opens the window with what is wrong with the whole file, or says there is nothing.
    pub(super) fn open_diagnostics(&mut self) {
        self.sync_documents();
        let (text, entries) = self.list_of_file();
        if entries.is_empty() {
            self.overlays
                .notifications_mut()
                .push(MessageKind::Info, "no diagnostics in this file");
            return;
        }
        // On the first at or after the cursor
        let at = self.scratch.first_selected().start;
        let next = entries.iter().position(|entry| entry.range.start >= at);
        self.overlays.open_diagnostics(&mut self.outputs);
        if let Some(window) = self.overlays.diagnostics_mut() {
            window.list(&text, entries);
            window.go_to_entry(next.unwrap_or_default());
        }
    }

    /// Makes the window say what the servers say now, if it is open.
    pub(super) fn refresh_diagnostics(&mut self) {
        if self.overlays.diagnostics_mut().is_none() {
            return;
        }
        self.sync_documents();
        let (text, entries) = self.list_of_file();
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

    /// The text of the window, and where each diagnostic is in it.
    fn list_of_file(&self) -> (String, Vec<Entry>) {
        let rope = self.scratch.buffer().rope();
        let mut text = String::new();
        let mut entries = Vec::new();
        let mut lines = 0;
        for problem in self.problems() {
            let start = problem.range.start;
            let first = rope.line_of_byte(start);
            if !entries.is_empty() {
                text.push('\n');
            }
            entries.push(Entry {
                line: lines,
                range: problem.range.clone(),
            });
            let column = rope
                .byte_slice(rope.byte_of_line(first)..start)
                .graphemes()
                .count();
            write!(text, "{}:{}  ", first + 1, column + 1).expect("writing to a string can't fail");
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{
        FilePath,
        config::Config,
        diagnostics::{Diagnostic, Position, Unit},
        frame::Area,
        input::{
            Input,
            action::{Action, EditorAction},
            key::{Key, KeyCode},
        },
        probe,
    };

    fn found(columns: Range<u32>, severity: Severity, message: &str) -> Diagnostic {
        Diagnostic {
            start: Position {
                line: 1,
                column: columns.start,
            },
            end: Position {
                line: 1,
                column: columns.end,
            },
            severity,
            message: message.into(),
            source: None,
            code: None,
        }
    }

    /// An editor that follows `settings` of `[diagnostics]`, on a file whose second line has
    /// `items`. The cursor is on the first line.
    fn editor_with(settings: &str, items: Box<[Diagnostic]>) -> Editor {
        editor_of(&format!("[diagnostics]\n{settings}"), items)
    }

    fn editor_of(config: &str, items: Box<[Diagnostic]>) -> Editor {
        let config = Config::parse(config).unwrap();
        let mut editor = Editor::new(Area::new(120, 30), &config).unwrap();
        editor.apply(Input::Theme(Box::new(probe::theme())));
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        editor.apply(Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: Box::from(&b"ok\nbad odd\nend"[..]),
            line: None,
        });
        editor.apply(Input::Diagnostics {
            path,
            server: "ra".into(),
            version: None,
            unit: Unit::Utf8,
            items,
        });
        editor
    }

    /// The same with an error on `bad` and a warning on `odd`.
    fn editor(settings: &str) -> Editor {
        let items = [
            found(0..3, Severity::Error, "the error"),
            found(4..7, Severity::Warning, "the warning"),
        ];
        editor_with(settings, items.into())
    }

    fn press(editor: &mut Editor, keys: &str) {
        for c in keys.chars() {
            editor.apply(Input::Key(Key::new(KeyCode::Char(c))));
        }
    }

    fn perform(editor: &mut Editor, action: EditorAction) {
        editor.apply(Input::Action(Action::Editor(action)));
    }

    fn screen(editor: &mut Editor) -> String {
        editor.finish_sliding();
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

    fn underlined(editor: &mut Editor) -> usize {
        let frame = editor.frame();
        frame
            .iter()
            .filter(|(_, cell)| probe::diagnostic(cell).is_some())
            .count()
    }

    #[test]
    fn everything_is_underlined_by_default() {
        assert_eq!(underlined(&mut editor("")), 6);
    }

    #[test]
    fn what_is_below_the_underline_level_is_not_underlined() {
        assert_eq!(underlined(&mut editor("underline = \"error\"")), 3);
    }

    #[test]
    fn nothing_is_underlined_when_underlines_are_off() {
        assert_eq!(underlined(&mut editor("underline = \"off\"")), 0);
    }

    #[test]
    fn the_text_after_a_line_counts_the_others() {
        assert!(screen(&mut editor("")).contains("● the error (+1)"));
    }

    #[test]
    fn the_count_of_the_others_can_be_left_out() {
        let shown = screen(&mut editor("show_count = false"));
        assert!(shown.contains("● the error"), "{shown}");
        assert!(!shown.contains("(+1)"), "{shown}");
    }

    #[test]
    fn what_is_below_the_inline_level_is_not_counted() {
        let shown = screen(&mut editor("inline = \"error\""));
        assert!(!shown.contains("(+1)"), "{shown}");
    }

    #[test]
    fn the_box_comes_up_for_what_is_at_the_hover_level() {
        let mut editor = editor("hover = \"error\"\ninline = \"off\"");
        press(&mut editor, "gn");
        assert!(screen(&mut editor).contains("the error"));
    }

    #[test]
    fn the_box_stays_away_for_what_is_below_the_hover_level() {
        let mut editor = editor("hover = \"error\"\ninline = \"off\"");
        press(&mut editor, "gngn");
        assert!(!screen(&mut editor).contains("the warning"));
    }

    #[test]
    fn asking_shows_what_is_at_the_cursor_when_the_box_is_off() {
        let mut editor = editor("hover = \"off\"\ninline = \"off\"");
        press(&mut editor, "gngn");
        perform(&mut editor, EditorAction::OpenLineDiagnostics);
        assert!(screen(&mut editor).contains("the warning"));
    }

    #[test]
    fn asking_shows_what_is_at_the_cursor_when_it_is_below_the_hover_level() {
        let mut editor = editor("hover = \"error\"\ninline = \"off\"");
        press(&mut editor, "gngn");
        perform(&mut editor, EditorAction::OpenLineDiagnostics);
        let shown = screen(&mut editor);
        assert!(shown.contains("the warning"), "{shown}");
        assert!(
            !shown.contains("the error"),
            "it is not at the cursor: {shown}"
        );
    }

    #[test]
    fn the_list_of_the_file_has_every_severity() {
        let mut editor = editor("inline = \"off\"\nhover = \"off\"\nunderline = \"off\"");
        perform(&mut editor, EditorAction::OpenFileDiagnostics);
        let shown = screen(&mut editor);
        assert!(shown.contains("error: the error"), "{shown}");
        assert!(shown.contains("warning: the warning"), "{shown}");
    }

    #[test]
    fn the_jumps_go_to_every_severity() {
        let mut editor = editor("inline = \"off\"\nhover = \"off\"\nunderline = \"off\"");
        press(&mut editor, "gngn");
        assert_eq!(
            editor.scratch.first_selected().start,
            7,
            "where the warning starts"
        );
    }

    #[test]
    fn the_status_bar_counts_every_severity() {
        let off = "inline = \"off\"\nhover = \"off\"\nunderline = \"off\"";
        let row = |mut editor: Editor| screen(&mut editor).lines().last().unwrap().to_owned();
        let without = row(editor_with("", Box::default()));
        assert_ne!(row(editor(off)), without, "the counts are there");
        assert_eq!(row(editor(off)), row(editor("")));
    }

    /// The columns and rows of the box on screen, its border included.
    fn box_size(settings: &str) -> (usize, usize) {
        let message = "word ".repeat(200);
        let items = [found(0..3, Severity::Error, &message)];
        let mut editor = editor_of(&format!("[hover]\n{settings}"), items.into());
        press(&mut editor, "gn");
        let shown = screen(&mut editor);
        let rows: Vec<_> = shown.lines().collect();
        let top = rows.iter().position(|row| row.contains('╭')).unwrap();
        let bottom = rows.iter().position(|row| row.contains('╰')).unwrap();
        let line: Vec<_> = rows[top].chars().collect();
        let left = line.iter().position(|&c| c == '╭').unwrap();
        let right = line.iter().position(|&c| c == '╮').unwrap();
        (right - left + 1, bottom - top + 1)
    }

    #[test]
    fn the_box_is_no_wider_than_the_config_says() {
        assert_eq!(box_size("max_width = 30").0, 30);
    }

    #[test]
    fn the_box_is_no_taller_than_the_config_says() {
        assert_eq!(box_size("max_height = 5").1, 5);
    }
}
