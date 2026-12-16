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
    // The frame the screen gave back, which holds what the terminal shows
    let mut buffer: Option<Frame> = None;
    // The scene that is on the screen, whose draws the buffer holds
    let mut shown: Option<usize> = None;
    // Time is what has gone since here, which every scene is told
    let began = Instant::now();
    scenes[current].enter(began.elapsed());
    loop {
        let wake = scenes[current].step(began.elapsed(), scene_area(area));
        let previous = buffer
            .take()
            .filter(|buffer| shown == Some(current) && buffer.area() == area);
        let drawn = frame(&mut scenes, current, area, previous);
        let replaced = screen.present(drawn, &mut stdout)?;
        // The first frame replaces none, so the buffer for the second is a copy of it
        buffer = replaced.or_else(|| screen.shown().cloned());
        shown = Some(current);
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

/// A frame of `area` with scene `current` on it and the gallery's line under it. It is drawn onto
/// `previous` when there is one, which holds what the scene drew last, and from nothing otherwise.
fn frame(
    scenes: &mut [Box<dyn Scene>],
    current: usize,
    area: Area,
    previous: Option<Frame>,
) -> Frame {
    let scene = &mut scenes[current];
    let kept = scene.kept(scene_area(area));
    let mut frame = match previous {
        Some(previous) if kept.is_some() => previous,
        _ => {
            scene.invalidate();
            Frame::new(area, None)
        }
    };
    draw(scene.as_mut(), &mut frame, kept);
    // Everything from scratch as well, which a box that should have been dirty shows up against
    #[cfg(debug_assertions)]
    if let Some(kept) = kept {
        let mut whole = Frame::new(area, None);
        scene.invalidate();
        draw(scene.as_mut(), &mut whole, Some(kept));
        for row in kept.row..kept.row + kept.area.rows {
            assert_same_row(&frame, &whole, row);
        }
    }

    let mut painter = Painter::new(&mut frame);
    let line = Rect::new(0, 0, area).split_bottom(1).0;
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

/// Draws `scene` into `frame`, with what is outside of `kept` blanked first.
fn draw(scene: &mut dyn Scene, frame: &mut Frame, kept: Option<Rect>) {
    let area = scene_area(frame.area());
    let mut painter = Painter::new(frame);
    match kept {
        None => painter.fill(area, Style::NONE),
        Some(kept) => painter.fill(area.split_top(kept.area.rows).1, Style::NONE),
    }
    scene.draw(&mut painter, area);
}

#[cfg(debug_assertions)]
fn assert_same_row(frame: &Frame, whole: &Frame, row: u16) {
    for (col, (cell, expected)) in (0..).zip(frame.row(row).iter().zip(whole.row(row))) {
        let looks = (cell.grapheme, cell.style, cell.covered);
        assert!(
            looks == (expected.grapheme, expected.style, expected.covered),
            "the cell at {col},{row} is not what a full draw gives, so a box should have been dirty"
        );
    }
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
                let shown = frame(&mut scenes, current, area, None);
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
