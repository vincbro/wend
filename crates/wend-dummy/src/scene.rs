//! A scene is one page of the gallery: something the editor draws, drawn here with nothing behind
//! it. A new feature gets a scene, or a place in one, to be seen and tried before it is put in
//! the editor.

use std::time::Duration;

use wend_term::{event::Key, frame::Rect};

use crate::{paint::Painter, scenes};

pub(crate) trait Scene {
    /// What the scene is called, which the program takes to start on it.
    fn name(&self) -> &'static str;

    /// The scene is shown now, at `now`, which is the time since the gallery began. It starts
    /// what it does over.
    fn enter(&mut self, _now: Duration) {}

    /// A key the gallery has no use for, which the scene may. The gallery keeps `q`, `n`, `p`,
    /// `Tab`, the digits, and `Esc` unless the scene wants it.
    fn key(&mut self, _key: Key, _now: Duration) {}

    /// Whether the scene has a use for `Esc`, which is then its and not the gallery's, who would
    /// end the program. A scene with layers says so while one that closes on it is open.
    fn wants_escape(&self) -> bool {
        false
    }

    /// Takes the scene to `now`, which is the time since the gallery began, and returns when it
    /// wants to be taken again, none when nothing in it moves. `area` is what it has to draw in.
    fn step(&mut self, _now: Duration, _area: Rect) -> Option<Duration> {
        None
    }

    /// The part of `area` that the scene draws only where something changed. The frame it is given
    /// holds there what its last draw left, and everywhere else is blank. None for a scene that
    /// draws all of itself each time.
    fn kept(&self, _area: Rect) -> Option<Rect> {
        None
    }

    /// What the scene drew before is not in the frame it gets next, so the next draw is of all of
    /// it.
    fn invalidate(&mut self) {}

    /// Draws the scene in `area`, which is the whole frame less the row for the gallery's own
    /// line. It is `&mut self` for the scenes that will keep what they animate between frames.
    fn draw(&mut self, painter: &mut Painter<'_>, area: Rect);
}

/// Every scene, in the order the gallery shows them.
pub(crate) fn all() -> Vec<Box<dyn Scene>> {
    scenes::all()
}
