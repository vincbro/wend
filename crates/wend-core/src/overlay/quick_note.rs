use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
};
use wend_text::{Mode, buffer::Buffer};
use wend_ui::Handled;
use wend_widgets::{
    divider,
    window::{Fitted, Shape},
};

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, OverlayAction, OverlayKind, QuickNoteAction},
        key::Key,
    },
    output::Output,
    text_box::TextBox,
};

const WIDTH: u8 = 75;
const MAX_HEIGHT: u16 = 16;

/// Floating input overlay (`<leader>q`) that captures the current selection (or cursor line)
/// from anywhere in the editor and sends a note with that context straight to the Orchestra.
///
/// After every public call `header` is read-only and never in insert mode. `check_invariants`
/// checks it.
#[derive(Debug)]
pub(crate) struct QuickNoteOverlay {
    header: TextBox,
    input: TextBox,
    source: Box<str>,
    lines: (usize, usize),
    snippet: Box<str>,
    submitted: Option<Box<str>>,
}

impl QuickNoteOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut header = TextBox::new(empty, config, Target::TextBox)?;
        header.text_mut().set_read_only(true);
        header.set_frozen(true);
        header.text_mut().set_growable();

        let input = TextBox::new(empty, config, Target::Overlay(OverlayKind::QuickNote))?;

        let overlay = Self {
            header,
            input,
            source: "".into(),
            lines: (1, 1),
            snippet: "".into(),
            submitted: None,
        };
        overlay.check_invariants();
        Ok(overlay)
    }

    pub(crate) fn open(&mut self, source: &str, start_line: usize, end_line: usize, snippet: &str) {
        self.source = source.into();
        self.lines = (start_line, end_line);
        self.snippet = snippet.into();
        self.submitted = None;

        let range = format_line_range(start_line, end_line);
        let preview = first_preview_line(snippet);
        let header_text = if preview.is_empty() {
            format!("Note for Orchestra · {source}:{range}")
        } else {
            format!("Note for Orchestra · {source}:{range}\n> {preview}")
        };
        drop(self.header.open_buffer(Buffer::from(header_text.as_str())));
        self.header.text_mut().set_mode(Mode::Normal);

        drop(self.input.open_buffer(Buffer::new()));
        self.input.text_mut().set_mode(Mode::Insert);
        self.check_invariants();
    }

    pub(crate) fn take_submitted(&mut self) -> Option<Box<str>> {
        self.submitted.take()
    }

    fn format_prompt(&self, note: &str) -> Box<str> {
        let range = format_line_range(self.lines.0, self.lines.1);
        let trimmed = self.snippet.trim();
        if trimmed.is_empty() {
            format!("**Context (`{}:{range}`):**\n\n{note}", self.source).into()
        } else {
            format!(
                "**Context (`{}:{range}`):**\n```\n{trimmed}\n```\n\n{note}",
                self.source
            )
            .into()
        }
    }
}

impl Overlay for QuickNoteOverlay {
    fn title(&self) -> &'static str {
        "Quick Note"
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some("Esc then Enter send · Esc close")
    }
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.input.key_press(key, requests);
        let send = requests.iter().any(|action| {
            matches!(
                action,
                Action::Overlay(OverlayAction::QuickNote(QuickNoteAction::Send))
            )
        });
        if !send {
            self.check_invariants();
            return Ok(handled);
        }
        requests.retain(|action| {
            !matches!(
                action,
                Action::Overlay(OverlayAction::QuickNote(QuickNoteAction::Send))
            )
        });
        let raw = self.input.text().buffer().rope().to_string();
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            self.submitted = Some(self.format_prompt(trimmed));
        }
        drop(self.input.open_buffer(Buffer::new()));
        self.input.text_mut().set_mode(Mode::Normal);
        self.check_invariants();
        Ok(Handled::Close)
    }

    fn close(&mut self) -> Option<Output> {
        None
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.header.set_config(config)?;
        self.input.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Content(Fitted {
            cols: WIDTH,
            rows: MAX_HEIGHT,
        }))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.header.check_invariants();
        self.input.check_invariants();
        assert!(
            self.header.text().is_read_only(),
            "quick note header is read-only"
        );
        assert!(
            self.header.text().mode() != Mode::Insert,
            "quick note header never enters insert mode"
        );
    }
}

impl Element for QuickNoteOverlay {
    fn is_dirty(&self) -> bool {
        self.header.is_dirty() || self.input.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let header_rows = self.header.rows(cols, 3).max(1);
        let input_rows = 5;
        header_rows.saturating_add(1 + input_rows).min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let max_header = rect.area.rows.saturating_sub(2).clamp(1, 3);
        let header_rows = self.header.rows(rect.area.cols, max_header).max(1);
        let (top, below_header) = rect.split_top(header_rows);
        let (div_top, body) = below_header.split_top(1);
        canvas.child(&mut self.header, top);
        divider::draw(div_top, canvas);
        canvas.child(&mut self.input, body);
    }
}

fn format_line_range(start: usize, end: usize) -> String {
    if start == end {
        format!("L{start}")
    } else {
        format!("L{start}-L{end}")
    }
}

fn first_preview_line(snippet: &str) -> String {
    let first = snippet
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("")
        .trim();
    if first.chars().count() <= 64 {
        first.to_owned()
    } else {
        let cut: String = first.chars().take(61).collect();
        format!("{cut}...")
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::key::KeyCode;

    #[test]
    fn quick_note_formats_context_and_note_on_send() {
        let config = Config::default();
        let mut overlay = QuickNoteOverlay::new(&config).expect("default config builds overlay");
        overlay.open("src/main.rs", 10, 14, "fn main() {}\n");

        let mut requests = Vec::new();
        for c in "check error handling".chars() {
            drop(overlay.key_press(Key::new(KeyCode::Char(c)), &mut requests));
        }
        drop(overlay.key_press(Key::new(KeyCode::Esc), &mut requests));
        let outcome = overlay
            .key_press(Key::new(KeyCode::Enter), &mut requests)
            .expect("sends note");
        assert_eq!(outcome, Handled::Close);

        let submitted = overlay.take_submitted().expect("submitted prompt");
        assert!(submitted.contains("src/main.rs:L10-L14"));
        assert!(submitted.contains("fn main() {}"));
        assert!(submitted.contains("check error handling"));
    }
}
