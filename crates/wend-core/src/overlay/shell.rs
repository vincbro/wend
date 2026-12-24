use std::time::Duration;

use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
};
use wend_text::{Mode, buffer::Buffer};
use wend_ui::{Handled, Loading};
use wend_widgets::{
    text,
    window::{Shape, Share},
};

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, OverlayKind},
        key::Key,
    },
    output::{Output, SHELL_OUTPUT_LIMIT},
    text_box::TextBox,
};

#[cfg(test)]
mod fuzz;

/// A read-only box of what a command prints, over the middle of the editor, filled as the
/// frontend sends it.
///
/// Only the user closes it, and the command ends when it does: closing asks the frontend to stop
/// it and throws the text away. A command that ends by itself leaves its output where it is, with
/// a last line when it failed. One that prints more than `SHELL_OUTPUT_LIMIT` bytes is stopped,
/// and the output ends in a line that says so. The box answers to `[keys.shell.<mode>]`.
///
/// After every public call the box is read-only and not in insert mode, since nothing is typed
/// in it, and holds no more than the limit plus the lines this adds. The box is covered only
/// while a command runs. `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct ShellOverlay {
    output: TextBox,
    /// The number of the newest command, which what it prints carries.
    id: u64,
    /// Whether the newest command is still running.
    running: bool,
    /// How many bytes the command printed, which the text is cut at.
    printed: usize,
    /// The wait for the first thing the command prints, which covers the box while it lasts.
    loading: Loading,
    /// The time since the editor started, as last told.
    now: Duration,
}

impl ShellOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let mut output = TextBox::new(
            Rect::new(0, 0, Area::new(0, 0)),
            config,
            Target::Overlay(OverlayKind::Shell),
        )?;
        output.text_mut().set_read_only(true);
        output.set_searchable(true);
        Ok(Self {
            output,
            id: 0,
            running: false,
            printed: 0,
            loading: text::loading(config.animation.loading_delay.duration()),
            now: Duration::ZERO,
        })
    }

    /// Says it is `now` since the editor started.
    pub(crate) fn tick(&mut self, now: Duration) {
        self.now = now.max(self.now);
        self.loading.step(self.now);
    }

    /// When it next looks different with no input, none while nothing is waited for.
    pub(crate) fn next_wake(&self) -> Option<Duration> {
        self.loading.next_wake(self.now)
    }

    /// Starts showing what `command` prints, which is asked of the frontend with the output
    /// returned. What the last command printed is gone.
    pub(crate) fn start(&mut self, command: &str) -> Output {
        self.clear();
        self.id += 1;
        self.running = true;
        self.loading.start(self.now);
        self.check_invariants();
        Output::Shell {
            id: self.id,
            command: command.into(),
        }
    }

    /// Adds what command `id` printed. Output of a command that was stopped is dropped. Returns
    /// the output to stop the command with, when it printed more than the limit.
    pub(crate) fn print(&mut self, id: u64, text: &str) -> Option<Output> {
        if !self.running || id != self.id {
            return None;
        }
        if !text.is_empty() {
            self.loading.stop();
        }
        let room = SHELL_OUTPUT_LIMIT.saturating_sub(self.printed);
        let kept = floor_boundary(text, room);
        self.output.text_mut().append(&text[..kept]);
        self.printed += kept;
        let stop = if kept < text.len() || self.printed >= SHELL_OUTPUT_LIMIT {
            self.end_line("[output cut]");
            self.running = false;
            Some(Output::ShellStop { id })
        } else {
            None
        };
        self.check_invariants();
        stop
    }

    /// Says command `id` ended, with a last line when it didn't end well.
    pub(crate) fn exited(&mut self, id: u64, status: Option<i32>) {
        if !self.running || id != self.id {
            return;
        }
        self.running = false;
        self.loading.stop();
        match status {
            Some(0) => {}
            Some(code) => self.end_line(&format!("[exited with status {code}]")),
            None => self.end_line("[stopped by a signal]"),
        }
        self.check_invariants();
    }

    /// The command `id` could not be started, so there is nothing to show.
    pub(crate) fn failed(&mut self, id: u64) -> bool {
        let waiting = self.running && id == self.id;
        if waiting {
            self.running = false;
            self.loading.stop();
            self.clear();
        }
        self.check_invariants();
        waiting
    }

    /// Stops what is shown: asks for the command to be stopped if it still runs, and throws away
    /// the text.
    pub(crate) fn stop(&mut self) -> Option<Output> {
        let output = self.running.then_some(Output::ShellStop { id: self.id });
        self.running = false;
        self.loading.stop();
        self.clear();
        self.check_invariants();
        output
    }

    /// Ends the text with `line` on a line of its own.
    fn end_line(&mut self, line: &str) {
        let output = &mut self.output;
        let rope = output.text().buffer().rope();
        let breaks = rope.byte_len() == 0 || rope.byte(rope.byte_len() - 1) == b'\n';
        let text = output.text_mut();
        if !breaks {
            text.append("\n");
        }
        text.append(line);
        text.append("\n");
    }

    fn clear(&mut self) {
        self.printed = 0;
        let output = &mut self.output;
        drop(output.open_buffer(Buffer::new()));
        output.text_mut().set_mode(Mode::Normal);
    }
}

/// The largest index up to `limit` that `text` can be cut at without splitting a character.
fn floor_boundary(text: &str, limit: usize) -> usize {
    let mut at = limit.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

impl Overlay for ShellOverlay {
    fn title(&self) -> &'static str {
        "Shell"
    }
    /// Feeds `key` to the box and leaves the editor's requests in `requests`, which this clears
    /// first.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.output.key_press(key, requests);
        // The text is the command's, so there is nothing to type
        if self.output.text().mode() == Mode::Insert {
            self.output.text_mut().set_mode(Mode::Normal);
        }
        self.check_invariants();
        Ok(handled)
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.loading
            .set_delay(config.animation.loading_delay.duration());
        Ok(self.output.set_config(config)?)
    }

    /// The command of a closed window is stopped, since nobody reads what it prints.
    fn close(&mut self) -> Option<Output> {
        // Before the text it searched is thrown away
        self.output.close_find();
        self.stop()
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Share(Share { cols: 80, rows: 70 }))
    }

    /// Checks the rules of the box. Debug builds only.
    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            !self.loading.is_waiting() || self.running,
            "only a command that runs is waited for"
        );
        let output = &self.output;
        output.check_invariants();
        assert!(
            output.text().is_read_only(),
            "the text is the command's, and is never typed in"
        );
        assert!(
            output.text().mode() != Mode::Insert,
            "key_press takes the box out of insert mode"
        );
        assert!(
            self.printed <= SHELL_OUTPUT_LIMIT,
            "print keeps no more than the limit"
        );
    }
}

impl Element for ShellOverlay {
    fn is_dirty(&self) -> bool {
        self.output.is_dirty() || self.loading.is_dirty()
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.loading.clear_dirty();
        if let Some(frame) = self.loading.frame() {
            text::cover(canvas, rect, usize::from(frame));
            self.output.text_mut().mark_drawn();
            return;
        }
        canvas.child(&mut self.output, rect);
    }
}

#[cfg(test)]
mod tests {
    use wend_term::{frame::Frame, theme::Theme};

    use super::*;

    fn overlay() -> ShellOverlay {
        ShellOverlay::new(&Config::default()).unwrap()
    }

    fn text(overlay: &ShellOverlay) -> String {
        overlay.output.text().buffer().rope().to_string()
    }

    /// What the overlay draws in a box of 30 by 3, as one line of text.
    fn drawn(overlay: &mut ShellOverlay) -> String {
        let area = Area::new(30, 3);
        let mut frame = Frame::new(area, None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        overlay.render(Rect::new(0, 0, area), &mut canvas);
        (0..area.rows)
            .flat_map(|row| {
                frame
                    .row(row)
                    .iter()
                    .map(|cell| cell.grapheme.as_str_sanitize())
            })
            .collect()
    }

    #[test]
    fn a_command_is_covered_from_its_start_until_it_prints_or_ends() {
        let mut overlay = overlay();
        let Output::Shell { id, .. } = overlay.start("ls") else {
            panic!("start asks for the command to run");
        };
        assert!(drawn(&mut overlay).contains("Loading"), "from the start");

        overlay.print(id, "");
        assert!(
            drawn(&mut overlay).contains("Loading"),
            "nothing is not an answer"
        );
        overlay.print(id, "a\n");
        let printed = drawn(&mut overlay);
        assert!(!printed.contains("Loading"), "the first line ends it");
        assert!(printed.contains('a'));

        let Output::Shell { id, .. } = overlay.start("true") else {
            panic!("start asks for the command to run");
        };
        overlay.exited(id, Some(0));
        assert!(
            !drawn(&mut overlay).contains("Loading"),
            "so does an end with no text"
        );
        assert_eq!(overlay.next_wake(), None);
    }

    #[test]
    fn a_command_that_is_stopped_or_fails_to_start_is_not_covered() {
        let mut overlay = overlay();
        overlay.start("sleep 9");
        overlay.stop();
        assert!(!drawn(&mut overlay).contains("Loading"));

        let Output::Shell { id, .. } = overlay.start("nope") else {
            panic!("start asks for the command to run");
        };
        overlay.failed(id);
        assert!(!drawn(&mut overlay).contains("Loading"));
    }

    #[test]
    fn what_a_command_prints_is_added_in_order() {
        let mut overlay = overlay();
        let Output::Shell { id, command } = overlay.start("ls") else {
            panic!("start asks for the command to run");
        };
        assert_eq!(&*command, "ls");

        assert!(overlay.print(id, "a\n").is_none());
        assert!(overlay.print(id, "b\n").is_none());

        assert_eq!(text(&overlay), "a\nb\n");
    }

    #[test]
    fn output_of_a_command_that_is_not_the_newest_is_dropped() {
        let mut overlay = overlay();
        let Output::Shell { id: first, .. } = overlay.start("ls") else {
            panic!("a command");
        };
        drop(overlay.stop());
        let Output::Shell { id: second, .. } = overlay.start("pwd") else {
            panic!("a command");
        };

        overlay.print(first, "late\n");
        overlay.print(second, "now\n");

        assert_eq!(text(&overlay), "now\n", "the stopped command says nothing");
    }

    #[test]
    fn closing_stops_a_running_command_and_clears_the_text() {
        let mut overlay = overlay();
        let Output::Shell { id, .. } = overlay.start("yes") else {
            panic!("a command");
        };
        overlay.print(id, "y\n");

        let stop = overlay.stop();

        assert!(matches!(stop, Some(Output::ShellStop { id: stopped }) if stopped == id));
        assert_eq!(text(&overlay), "", "the output is thrown away");
        assert!(overlay.stop().is_none(), "nothing runs to be stopped twice");
    }

    #[test]
    fn a_command_that_ended_leaves_its_output_and_is_not_stopped() {
        let mut overlay = overlay();
        let Output::Shell { id, .. } = overlay.start("ls") else {
            panic!("a command");
        };
        overlay.print(id, "a\n");
        overlay.exited(id, Some(0));

        assert_eq!(text(&overlay), "a\n", "a clean end adds nothing");
        assert!(overlay.stop().is_none(), "it ended on its own");
    }

    #[test]
    fn a_failed_command_ends_its_output_with_the_status() {
        let mut overlay = overlay();
        let Output::Shell { id, .. } = overlay.start("false") else {
            panic!("a command");
        };
        overlay.print(id, "no newline");
        overlay.exited(id, Some(2));

        assert_eq!(text(&overlay), "no newline\n[exited with status 2]\n");
    }

    #[test]
    fn output_past_the_limit_is_cut_and_the_command_stopped() {
        let mut overlay = overlay();
        let Output::Shell { id, .. } = overlay.start("yes") else {
            panic!("a command");
        };
        let chunk = "y\n".repeat(SHELL_OUTPUT_LIMIT / 2 + 8);

        let stop = overlay.print(id, &chunk);

        assert!(
            matches!(stop, Some(Output::ShellStop { .. })),
            "the limit stops it"
        );
        assert!(text(&overlay).ends_with("[output cut]\n"));
        assert!(
            overlay.print(id, "more\n").is_none() && !text(&overlay).contains("more"),
            "nothing is added after the cut"
        );
    }

    #[test]
    fn a_cut_never_splits_a_character() {
        assert_eq!(
            floor_boundary("aé", 2),
            1,
            "é is two bytes, and starts at 1"
        );
        assert_eq!(floor_boundary("abc", 99), 3);
    }
}
