//! Motion in `wend-ui`: boxes that slide with each way of easing, and a bar that grows by the
//! fraction of a cell. Nothing here is drawn on a clock: the scene says when it next wants to be
//! drawn and the gallery waits that long, so a scene that has stopped moving is not drawn at all.
//!
//! `r` starts it again, and `d` turns it round while it is moving, from where it is.

use std::time::Duration;

use az::SaturatingAs;
use wend_term::{
    event::{Key, KeyCode},
    frame::Rect as Cells,
    units,
};
use wend_ui::{Animator, Easing, Fixed, Id, Rect, snap};

use crate::{paint::Painter, palette, scene::Scene};

/// The values move from 0 to this, and a position is that share of the room there is.
const WHOLE: i32 = 100;
const LENGTH: Duration = Duration::from_millis(1500);
/// The width of a box, in cells.
const BOX: i32 = 13;
/// Where the lanes begin, past their labels.
const TRACK: u16 = 15;

const LANES: [(&str, Easing); 4] = [
    ("linear", Easing::Linear),
    ("ease in", Easing::EaseIn),
    ("ease out", Easing::EaseOut),
    ("ease in-out", Easing::EaseInOut),
];

pub(crate) struct Motion {
    animator: Animator,
    /// Whether it is on its way to the far end.
    forward: bool,
    /// How many times it has been taken to a time since it started.
    steps: u32,
    /// The time of the last step, and when the next was asked for.
    now: Duration,
    wake: Option<Duration>,
}

impl Motion {
    pub(crate) fn new() -> Self {
        Self {
            animator: Animator::new(),
            forward: true,
            steps: 0,
            now: Duration::ZERO,
            wake: None,
        }
    }

    fn lane(index: usize) -> Id {
        Id::new(u32::try_from(index).unwrap_or(0))
    }

    /// The bar that grows, after the lanes.
    fn bar() -> Id {
        Self::lane(LANES.len())
    }

    fn ids() -> impl Iterator<Item = Id> {
        (0..=LANES.len()).map(Self::lane)
    }

    /// Where the motion is on its way to.
    fn target(&self) -> Fixed {
        Fixed::from_units(if self.forward { WHOLE } else { 0 })
    }

    fn start(&mut self, now: Duration) {
        self.animator.step(now, units::CELL);
        self.forward = true;
        self.steps = 0;
        for id in Self::ids() {
            self.animator.set(id, Fixed::ZERO);
        }
        self.go(now);
    }

    /// Sets every value moving to the target, from where it is at `now`.
    fn go(&mut self, now: Duration) {
        let target = self.target();
        for (index, (_, easing)) in LANES.iter().enumerate() {
            self.animator
                .animate(now, Self::lane(index), target, LENGTH, *easing);
        }
        self.animator
            .animate(now, Self::bar(), target, LENGTH, Easing::EaseInOut);
    }
}

/// The cells there are for a box to travel along in `area`, which a value of 100 is the end of.
fn room(area: Cells) -> i32 {
    (i32::from(area.area.cols) - i32::from(TRACK) - 2 - BOX).max(1)
}

/// What a value is as a position in units, given the cells it has to travel.
fn position(value: Fixed, room: i32) -> Fixed {
    let raw = i64::from(value.raw()) * i64::from(room) / i64::from(WHOLE);
    Fixed::from_raw(raw.saturating_as())
}

/// How many units of the value are a cell, which is what the step has to be so that a wake is
/// asked for when a box moves a cell, whatever the width.
fn cell_in_values(room: i32) -> Fixed {
    Fixed::from_raw((i64::from(Fixed::from_units(WHOLE).raw()) / i64::from(room)).saturating_as())
}

impl Scene for Motion {
    fn name(&self) -> &'static str {
        "motion"
    }

    fn enter(&mut self, now: Duration) {
        self.start(now);
    }

    fn key(&mut self, key: Key, now: Duration) {
        match key.code {
            KeyCode::Char('r') => self.start(now),
            KeyCode::Char('d') => {
                // The values turn from where they are at now
                self.forward = !self.forward;
                self.go(now);
            }
            _ => {}
        }
    }

    fn step(&mut self, now: Duration, area: Cells) -> Option<Duration> {
        self.steps += 1;
        self.wake = self.animator.step(now, cell_in_values(room(area)));
        self.now = self.animator.now();
        self.wake
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        let room = room(area);
        let left = area.col + TRACK;
        painter.text(area.col + 2, area.row + 1, "motion", palette::TITLE);
        for (index, (name, _)) in LANES.iter().enumerate() {
            let row = area.row + 3 + 2 * u16::try_from(index).unwrap_or(0);
            painter.text(area.col + 2, row, name, palette::DIM);
            let value = self.animator.value(Self::lane(index));
            let at = Rect::new(
                position(value, room),
                Fixed::ZERO,
                Fixed::from_units(BOX),
                Fixed::ONE,
            );
            let cells = snap(at, units::CELL);
            let col = left.saturating_add(u16::try_from(cells.left).unwrap_or(0));
            let blank = " ".repeat(usize::try_from(cells.width).unwrap_or(0));
            painter.text(col, row, &blank, palette::CHOSEN);
            painter.text(col + 1, row, name, palette::CHOSEN);
        }
        self.draw_bar(painter, area, room);
        self.draw_facts(painter, area, room);
    }
}

impl Motion {
    /// A bar that grows from the left, whole cells and then the eighth of one that is left, so
    /// it moves smoother than a cell at a time.
    fn draw_bar(&self, painter: &mut Painter<'_>, area: Cells, room: i32) {
        const EIGHTHS: [&str; 7] = ["▏", "▎", "▍", "▌", "▋", "▊", "▉"];
        let row = area.row + 3 + 2 * u16::try_from(LANES.len()).unwrap_or(0);
        painter.text(area.col + 2, row, "fraction", palette::DIM);
        let end = position(self.animator.value(Self::bar()), room + BOX);
        let whole = u16::try_from(end.floor().max(0)).unwrap_or(0);
        let left = area.col + TRACK;
        painter.text(left, row, &"█".repeat(usize::from(whole)), palette::OK);
        // The fraction is 256ths of a cell, so the eighth is the 32nds
        let eighth = usize::try_from((end.raw() & 255) / 32).unwrap_or(0);
        if let Some(part) = eighth.checked_sub(1).and_then(|at| EIGHTHS.get(at)) {
            painter.text(left + whole, row, part, palette::OK);
        }
    }

    fn draw_facts(&self, painter: &mut Painter<'_>, area: Cells, room: i32) {
        let row = area.row + area.area.rows.saturating_sub(4);
        let first = self.animator.value(Self::lane(0));
        let next = self.wake.map_or_else(
            || "nothing, so it is waiting".to_owned(),
            |wake| format!("in {} ms", wake.saturating_sub(self.now).as_millis()),
        );
        let facts = [
            format!(
                "linear is at {} of {WHOLE}, which is cell {} of {room}",
                first,
                snap(
                    Rect::new(position(first, room), Fixed::ZERO, Fixed::ONE, Fixed::ONE),
                    units::CELL,
                )
                .left
            ),
            format!("drawn {} times, and the next draw is {next}", self.steps),
            "a clock of 60 a second would draw 90 times in the 1.5 s it takes".to_owned(),
            "r starts it again, d turns it round where it is".to_owned(),
        ];
        for (offset, fact) in (0..).zip(&facts) {
            painter.text(area.col + 2, row + offset, fact, palette::DIM);
        }
    }
}

#[cfg(test)]
mod tests {
    use wend_term::frame::Area;

    use super::*;

    fn area() -> Cells {
        Cells::new(0, 0, Area::new(80, 23))
    }

    /// Takes the scene through its motion, asking it when to step and stepping then.
    fn run(scene: &mut Motion) -> (u32, Duration) {
        scene.enter(Duration::ZERO);
        let mut now = Duration::ZERO;
        let mut wake = scene.step(now, area());
        let mut draws = 0;
        while let Some(next) = wake {
            assert!(next > now, "a wake is always ahead");
            now = next;
            wake = scene.step(now, area());
            draws += 1;
            assert!(draws < 1000, "it never stops");
        }
        (draws, now)
    }

    #[test]
    fn it_asks_to_be_drawn_until_it_is_over_and_then_not_at_all() {
        let mut scene = Motion::new();

        let (draws, over) = run(&mut scene);

        assert!(over <= LENGTH + Duration::from_millis(50), "{over:?}");
        assert!(draws > 20, "it moves {draws} times");
        assert!(draws <= 91, "no more than the least gap allows: {draws}");
        assert!(scene.wake.is_none());
    }

    #[test]
    fn it_ends_where_it_was_sent() {
        let mut scene = Motion::new();
        run(&mut scene);
        // The last wake showed the last cell, what is left of the motion is too small to see
        // and nothing was asked for, so it ends at the next step whenever that comes
        scene.step(LENGTH * 2, area());

        for index in 0..LANES.len() {
            assert_eq!(
                scene.animator.value(Motion::lane(index)),
                Fixed::from_units(WHOLE)
            );
        }
        scene.key(Key::new(KeyCode::Char('d')), LENGTH * 2);
        scene.step(LENGTH * 5, area());
        assert_eq!(
            scene.animator.value(Motion::lane(0)),
            Fixed::ZERO,
            "and back"
        );
    }

    #[test]
    fn turning_round_goes_on_from_where_it_is() {
        let mut scene = Motion::new();
        scene.enter(Duration::ZERO);
        scene.step(Duration::from_millis(600), area());
        let before = scene.animator.value(Motion::lane(0));

        scene.key(Key::new(KeyCode::Char('d')), Duration::from_millis(600));

        assert_eq!(scene.animator.value(Motion::lane(0)), before, "no jump");
        assert!(scene.animator.is_moving());
    }
}
