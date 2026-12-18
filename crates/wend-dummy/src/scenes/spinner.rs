//! Spinners, each with its own frames and its own speed, spun by `wend-ui`'s `Animator`. The scene
//! asks to be drawn when the next of them changes and not before, so while they are stopped it is
//! not drawn at all.
//!
//! `space` stops and starts them.

use std::{num::NonZeroU16, time::Duration};

use az::SaturatingAs;
use wend_term::{
    event::{Key, KeyCode},
    frame::Rect,
    units,
};
use wend_ui::{Animator, Id};

use crate::{paint::Painter, palette, scene::Scene};

/// Frames that are shown one after the other, each for as long, over and over.
struct Spinner {
    name: &'static str,
    frames: &'static [&'static str],
    each: Duration,
    /// What it might be waiting for.
    doing: &'static str,
}

const fn spinner(
    name: &'static str,
    milliseconds: u64,
    frames: &'static [&'static str],
    doing: &'static str,
) -> Spinner {
    Spinner {
        name,
        frames,
        each: Duration::from_millis(milliseconds),
        doing,
    }
}

const SPINNERS: [Spinner; 6] = [
    spinner(
        "braille",
        80,
        &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"],
        "rust-analyzer is indexing",
    ),
    spinner(
        "orbit",
        100,
        &["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"],
        "searching the files",
    ),
    spinner("line", 130, &["|", "/", "-", "\\"], "running cargo test"),
    spinner(
        "arc",
        120,
        &["◜", "◠", "◝", "◞", "◡", "◟"],
        "loading the grammar",
    ),
    spinner("quarter", 180, &["◴", "◷", "◶", "◵"], "saving"),
    spinner(
        "dots",
        320,
        &["   ", ".  ", ".. ", "..."],
        "waiting for the server",
    ),
];

pub(crate) struct SpinnerScene {
    animator: Animator,
    /// How many times the scene has been taken to a time since it was entered.
    steps: u32,
}

impl SpinnerScene {
    pub(crate) fn new() -> Self {
        Self {
            animator: Animator::new(),
            steps: 0,
        }
    }

    fn ids() -> impl Iterator<Item = (Id, &'static Spinner)> {
        (0..).map(Id::new).zip(&SPINNERS)
    }

    fn start(&mut self, now: Duration) {
        for (id, spinner) in Self::ids() {
            let frames = NonZeroU16::new(spinner.frames.len().saturating_as());
            self.animator
                .spin(now, id, frames.unwrap_or(NonZeroU16::MIN), spinner.each);
        }
    }

    fn stop(&mut self) {
        for (id, _) in Self::ids() {
            self.animator.stop(id);
        }
    }

    /// What `spinner`, whose value is `id`, shows as of the last step.
    fn frame(&self, id: Id, spinner: &Spinner) -> &'static str {
        let at: usize = self.animator.value(id).floor().saturating_as();
        spinner.frames.get(at).copied().unwrap_or_default()
    }
}

impl Scene for SpinnerScene {
    fn name(&self) -> &'static str {
        "spinner"
    }

    fn enter(&mut self, now: Duration) {
        *self = Self::new();
        self.start(now);
    }

    fn key(&mut self, key: Key, now: Duration) {
        if key.code != KeyCode::Char(' ') {
            return;
        }
        if self.animator.is_moving() {
            // So they stop on the frames of now
            self.animator.step(now, units::CELL);
            self.stop();
        } else {
            self.start(now);
        }
    }

    fn step(&mut self, now: Duration, _area: Rect) -> Option<Duration> {
        self.steps += 1;
        self.animator.step(now, units::CELL)
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Rect) {
        let left = area.col + 2;
        painter.text(left, area.row + 1, "spinner", palette::TITLE);
        for (row, (id, spinner)) in (area.row + 3..).step_by(2).zip(Self::ids()) {
            painter.text(left, row, spinner.name, palette::DIM);
            painter.text(left + 10, row, self.frame(id, spinner), palette::FUNCTION);
            painter.text(left + 14, row, spinner.doing, palette::PLAIN);
            let speed = format!("{} ms a frame", spinner.each.as_millis());
            painter.text(left + 42, row, &speed, palette::DIM);
        }
        let state = if self.animator.is_moving() {
            format!("drawn {} times, only when one of them changes", self.steps)
        } else {
            format!("stopped, drawn {} times and waiting for a key", self.steps)
        };
        let row = area.row + area.area.rows.saturating_sub(3);
        painter.text(left, row, &state, palette::DIM);
        painter.text(left, row + 1, "space stops and starts them", palette::DIM);
    }
}

#[cfg(test)]
mod tests {
    use wend_term::frame::Area;

    use super::*;

    const fn ms(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    fn area() -> Rect {
        Rect::new(0, 0, Area::new(80, 23))
    }

    #[test]
    fn it_asks_to_be_drawn_when_the_first_of_them_changes() {
        let mut scene = SpinnerScene::new();
        scene.enter(ms(0));

        assert_eq!(scene.step(ms(0), area()), Some(ms(80)), "braille");
        assert_eq!(scene.step(ms(80), area()), Some(ms(100)), "then orbit");
    }

    #[test]
    fn stopped_they_ask_for_nothing_until_they_are_started_again() {
        let space = Key::new(KeyCode::Char(' '));
        let mut scene = SpinnerScene::new();
        scene.enter(ms(0));
        scene.key(space, ms(200));

        assert_eq!(scene.step(ms(5000), area()), None);

        scene.key(space, ms(9000));
        assert!(scene.step(ms(9000), area()).is_some());
    }
}
