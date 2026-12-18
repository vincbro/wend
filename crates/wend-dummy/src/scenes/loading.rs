//! What is shown while something is waited for: `wend-ui`'s `Loading`, which covers what is waited
//! for with a spinner once the wait is long enough to notice. `r` reads the next file, which takes
//! a while to come. The cover is over the pane of the file, and the keys go where they went, or
//! with `w` over the whole screen, which takes every key but `Esc`, which gives up the wait.
//! `[` and `]` change how long it takes to show, `{` and `}` how long the file takes to come.

use std::{num::NonZeroU16, time::Duration};

use az::SaturatingAs;
use wend_term::{
    cover,
    event::{Key, KeyCode},
    frame::{Area, Rect},
};
use wend_ui::Loading;

use crate::{
    paint::{Border, Painter},
    palette,
    scene::Scene,
};

const NUDGE: Duration = Duration::from_millis(50);
const LONGEST: Duration = Duration::from_millis(3000);

const FILES: [(&str, &[&str]); 3] = [
    (
        "main.rs",
        &[
            "fn main() {",
            "    let lines = read();",
            "    println!(\"{}\", lines.len());",
            "}",
        ],
    ),
    (
        "lib.rs",
        &[
            "pub fn read() -> Vec<String> {",
            "    std::fs::read_to_string(\"a.txt\")",
            "        .unwrap()",
            "        .lines()",
            "        .map(String::from)",
            "        .collect()",
            "}",
        ],
    ),
    (
        "notes.md",
        &["# Notes", "", "A preview that is read while you watch."],
    ),
];

/// Where the cover is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// Over the pane of the file, and the keys go where they went.
    Element,
    /// Over the whole screen, which takes every key.
    Screen,
}

pub(crate) struct LoadingScene {
    loading: Loading,
    delay: Duration,
    /// How long a file takes to come.
    read: Duration,
    scope: Scope,
    /// The file that shows, which is the one before while the next is read.
    shown: usize,
    /// The file that is read, and when it comes, while one is.
    coming: Option<(usize, Duration)>,
    now: Duration,
}

impl LoadingScene {
    pub(crate) fn new() -> Self {
        let delay = Duration::from_millis(50);
        let frames =
            NonZeroU16::new(cover::FRAMES.len().saturating_as()).unwrap_or(NonZeroU16::MIN);
        Self {
            loading: Loading::new(delay, cover::EACH, frames),
            delay,
            read: Duration::from_millis(1200),
            scope: Scope::Element,
            shown: 0,
            coming: None,
            now: Duration::ZERO,
        }
    }

    /// Whether the cover is up over everything, so a key is not for the scene.
    fn is_covering_the_screen(&self) -> bool {
        self.scope == Scope::Screen && self.loading.frame().is_some()
    }

    fn read_next(&mut self, now: Duration) {
        if self.coming.is_some() {
            return;
        }
        let next = (self.shown + 1) % FILES.len();
        self.coming = Some((next, now + self.read));
        self.loading.start(now);
    }

    fn give_up(&mut self) {
        self.coming = None;
        self.loading.stop();
    }

    fn nudged(value: Duration, up: bool) -> Duration {
        if up {
            (value + NUDGE).min(LONGEST)
        } else {
            value.saturating_sub(NUDGE)
        }
    }
}

impl Scene for LoadingScene {
    fn name(&self) -> &'static str {
        "loading"
    }

    fn enter(&mut self, now: Duration) {
        *self = Self::new();
        self.now = now;
    }

    fn wants_escape(&self) -> bool {
        self.is_covering_the_screen()
    }

    fn key(&mut self, key: Key, now: Duration) {
        if self.is_covering_the_screen() {
            // Nothing under the cover moves, whatever is pressed, but a wait may be given up
            if key.code == KeyCode::Esc {
                self.give_up();
            }
            return;
        }
        match key.code {
            KeyCode::Char('r') => self.read_next(now),
            KeyCode::Char('w') => {
                self.scope = match self.scope {
                    Scope::Element => Scope::Screen,
                    Scope::Screen => Scope::Element,
                };
            }
            KeyCode::Char('[' | ']') => {
                self.delay = Self::nudged(self.delay, key.code == KeyCode::Char(']'));
                self.loading.set_delay(self.delay);
            }
            KeyCode::Char('{' | '}') => {
                self.read = Self::nudged(self.read, key.code == KeyCode::Char('}'));
            }
            _ => {}
        }
    }

    fn step(&mut self, now: Duration, _area: Rect) -> Option<Duration> {
        self.now = now;
        if let Some((file, _)) = self.coming.filter(|&(_, at)| at <= now) {
            self.shown = file;
            self.coming = None;
            self.loading.stop();
        }
        let spin = self.loading.step(now);
        let arrives = self.coming.map(|(_, at)| at);
        [spin, arrives].into_iter().flatten().min()
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Rect) {
        let left = area.col + 2;
        painter.text(left, area.row + 1, "loading", palette::TITLE);
        let (name, lines) = FILES[self.shown];
        let pane = Rect::new(
            left,
            area.row + 3,
            Area::new(
                area.area.cols.saturating_sub(4),
                area.area.rows.saturating_sub(8),
            ),
        );
        painter.boxed(pane, Border::Rounded, palette::BORDER, name);
        painter.lines(
            Rect::new(
                pane.col + 2,
                pane.row + 1,
                Area::new(
                    pane.area.cols.saturating_sub(4),
                    pane.area.rows.saturating_sub(2),
                ),
            ),
            lines,
        );
        let waiting = match self.coming {
            Some((next, _)) => format!("reading {}", FILES[next].0),
            None => "nothing is waited for".to_owned(),
        };
        let row = area.row + area.area.rows.saturating_sub(4);
        painter.text(left, row, &waiting, palette::DIM);
        let setting = format!(
            "cover after {} ms, file takes {} ms, over the {}",
            self.delay.as_millis(),
            self.read.as_millis(),
            if self.scope == Scope::Element {
                "pane"
            } else {
                "whole screen"
            },
        );
        painter.text(left, row + 1, &setting, palette::DIM);
        painter.text(
            left,
            row + 2,
            "r reads the next file, w pane or screen, [ ] delay, { } read time, Esc gives up on the screen",
            palette::DIM,
        );
        if let Some(frame) = self.loading.frame() {
            let covered = match self.scope {
                Scope::Element => Rect::new(
                    pane.col + 1,
                    pane.row + 1,
                    Area::new(
                        pane.area.cols.saturating_sub(2),
                        pane.area.rows.saturating_sub(2),
                    ),
                ),
                Scope::Screen => Rect::new(
                    area.col,
                    area.row,
                    Area::new(area.area.cols, area.area.rows.saturating_sub(3)),
                ),
            };
            painter.fill(covered, palette::PLAIN);
            let words = cover::cover(covered.area, usize::from(frame));
            painter.text(
                covered.col + words.col,
                covered.row + words.row,
                &words.text,
                palette::FUNCTION,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn area() -> Rect {
        Rect::new(0, 0, Area::new(80, 23))
    }

    fn key(c: char) -> Key {
        Key::new(KeyCode::Char(c))
    }

    #[test]
    fn a_file_is_covered_only_once_it_takes_long() {
        let mut scene = LoadingScene::new();
        scene.enter(ms(0));
        scene.key(key('r'), ms(0));

        scene.step(ms(30), area());
        assert_eq!(scene.loading.frame(), None, "not yet");

        scene.step(ms(200), area());
        assert!(scene.loading.frame().is_some());

        scene.step(ms(1300), area());
        assert_eq!(scene.loading.frame(), None, "the file came");
        assert_eq!(scene.shown, 1);
    }

    #[test]
    fn the_pane_takes_keys_while_covered_and_the_screen_takes_none() {
        let mut scene = LoadingScene::new();
        scene.enter(ms(0));
        scene.key(key('r'), ms(0));
        scene.step(ms(200), area());
        scene.key(key('}'), ms(250));
        assert!(scene.read > ms(1200), "the pane still has its keys");

        scene.key(key('w'), ms(260));
        assert!(
            scene.is_covering_the_screen(),
            "w went to the pane, and now it is all of it"
        );

        let read = scene.read;
        scene.key(key('}'), ms(320));
        assert_eq!(scene.read, read, "nothing under the cover moves");
        assert!(scene.wants_escape());

        scene.key(Key::new(KeyCode::Esc), ms(330));
        assert!(!scene.is_covering_the_screen(), "the wait was given up");
        assert_eq!(scene.coming, None);
    }

    #[test]
    fn it_asks_for_the_time_the_cover_is_due_and_then_for_the_file() {
        let mut scene = LoadingScene::new();
        scene.enter(ms(0));
        scene.key(key('r'), ms(0));

        assert_eq!(scene.step(ms(0), area()), Some(ms(50)));
        assert_eq!(scene.step(ms(50), area()), Some(ms(130)));
    }
}
