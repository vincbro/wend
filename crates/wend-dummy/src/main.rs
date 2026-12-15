//! A gallery of what wend draws, for trying a new feature without the editor behind it:
//! `just dummy [scene]`. `Tab` shows the next scene, `Shift-Tab` the one before, a digit goes to
//! that scene, and `q` or `Esc` ends it.

use std::{env, io, time::Instant};

use wend_term::{
    event::{self, Event, Key, KeyCode},
    frame::{Area, Frame, Rect},
    screen::{Screen, TerminalGuard, size},
    style::Style,
};

use crate::{paint::Painter, scene::Scene};

mod paint;
mod palette;
mod scene;
mod scenes;
mod units;

fn main() -> io::Result<()> {
    let mut scenes = scene::all();
    let mut current = env::args()
        .nth(1)
        .and_then(|wanted| find(&scenes, &wanted))
        .unwrap_or(0);

    let _guard = TerminalGuard::enter()?;
    let mut screen = Screen::new();
    let mut stdout = io::stdout().lock();
    let mut area = size()?;
    // Time is what has gone since here, which every scene is told
    let began = Instant::now();
    scenes[current].enter(began.elapsed());
    loop {
        let wake = scenes[current].step(began.elapsed(), scene_area(area));
        screen.present(frame(&mut scenes, current, area), &mut stdout)?;
        // The wait is until the time the scene asked for, and for ever when it asked for none
        let wait = wake.map(|wake| wake.saturating_sub(began.elapsed()));
        match event::read_timeout(wait)? {
            // Time to step
            None => {}
            Some(Event::Resize(resized)) => area = resized,
            Some(Event::Key(key)) if key.code == KeyCode::Esc && scenes[current].wants_escape() => {
                scenes[current].key(key, began.elapsed());
            }
            Some(Event::Key(key)) => match go(key, current, scenes.len()) {
                Go::To(next) => {
                    current = next;
                    scenes[current].enter(began.elapsed());
                }
                Go::Quit => return Ok(()),
                Go::Stay => scenes[current].key(key, began.elapsed()),
            },
        }
    }
}

/// Where a key takes the gallery.
#[derive(Debug, PartialEq, Eq)]
enum Go {
    To(usize),
    Quit,
    Stay,
}

fn go(key: Key, current: usize, count: usize) -> Go {
    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => Go::Quit,
        KeyCode::Tab if key.modifiers.shift => Go::To((current + count - 1) % count),
        KeyCode::Tab | KeyCode::Char('n') => Go::To((current + 1) % count),
        KeyCode::Char('p') => Go::To((current + count - 1) % count),
        KeyCode::Char(digit) => digit
            .to_digit(10)
            .and_then(|digit| usize::try_from(digit).ok())
            .and_then(|digit| digit.checked_sub(1))
            .filter(|&index| index < count)
            .map_or(Go::Stay, Go::To),
        _ => Go::Stay,
    }
}

/// The scene called `wanted`, or the one with that number, counted from 1.
fn find(scenes: &[Box<dyn Scene>], wanted: &str) -> Option<usize> {
    scenes
        .iter()
        .position(|scene| scene.name().starts_with(wanted))
        .or_else(|| {
            let number: usize = wanted.parse().ok()?;
            number.checked_sub(1).filter(|&index| index < scenes.len())
        })
}

/// What a scene has to draw in, which is the frame less the row for the gallery's own line.
fn scene_area(area: Area) -> Rect {
    Rect::new(0, 0, area).split_bottom(1).1
}

/// A frame of `area` with scene `current` on it and the gallery's line under it.
fn frame(scenes: &mut [Box<dyn Scene>], current: usize, area: Area) -> Frame {
    let mut frame = Frame::new(area, None);
    let mut painter = Painter::new(&mut frame);
    let (line, scene_area) = Rect::new(0, 0, area).split_bottom(1);
    painter.fill(Rect::new(0, 0, area), Style::NONE);
    scenes[current].draw(&mut painter, scene_area);
    let text = format!(
        " {}/{}  {}   tab next · shift-tab previous · 1-{} jump · q quit",
        current + 1,
        scenes.len(),
        scenes[current].name(),
        scenes.len().min(9),
    );
    painter.fill(line, palette::STATUS);
    painter.text(line.col, line.row, &text, palette::STATUS);
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_draws_at_every_size_without_drawing_outside_the_frame() {
        let mut scenes = scene::all();
        for current in 0..scenes.len() {
            for (cols, rows) in [(0, 0), (1, 1), (2, 1), (5, 3), (20, 6), (80, 24), (200, 60)] {
                let area = Area::new(cols, rows);
                let shown = frame(&mut scenes, current, area);
                assert_eq!(shown.area(), area);
            }
        }
    }

    #[test]
    fn every_scene_has_a_name_of_its_own() {
        let scenes = scene::all();
        for (at, scene) in scenes.iter().enumerate() {
            let same = scenes
                .iter()
                .filter(|other| other.name() == scene.name())
                .count();
            assert_eq!(same, 1, "scene {at} shares its name");
        }
    }

    #[test]
    fn keys_move_through_the_scenes_and_wrap_round() {
        let key = |code| Key::new(code);
        assert_eq!(go(key(KeyCode::Tab), 2, 5), Go::To(3));
        assert_eq!(
            go(key(KeyCode::Tab), 4, 5),
            Go::To(0),
            "the last wraps to the first"
        );
        assert_eq!(go(key(KeyCode::Char('p')), 0, 5), Go::To(4));
        assert_eq!(
            go(key(KeyCode::Char('3')), 0, 5),
            Go::To(2),
            "digits count from 1"
        );
        assert_eq!(
            go(key(KeyCode::Char('9')), 0, 5),
            Go::Stay,
            "past the last is nothing"
        );
        assert_eq!(go(key(KeyCode::Char('q')), 0, 5), Go::Quit);
        let back = Key {
            modifiers: event::Modifiers {
                shift: true,
                ..event::Modifiers::default()
            },
            ..key(KeyCode::Tab)
        };
        assert_eq!(go(back, 0, 5), Go::To(4));
    }

    #[test]
    fn a_scene_is_found_by_the_start_of_its_name_or_by_its_number() {
        let scenes = scene::all();
        assert_eq!(find(&scenes, "over"), Some(0));
        assert_eq!(find(&scenes, "2"), Some(1));
        assert_eq!(find(&scenes, "nothing"), None);
    }
}
