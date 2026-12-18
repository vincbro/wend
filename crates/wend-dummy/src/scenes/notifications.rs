//! Notifications at the top right that slide in, move down for a newer one and slide out when
//! their time is up, to decide how they move before the editor does it. As in the editor, what
//! shows is the newest three that haven't expired, so one that was pushed out comes back when
//! there is room again.
//!
//! `i`, `w` and `e` say something, `b` says three things at once and `d` ends the middle one now.
//! `g` changes whether the others move while one slides or wait their turn, and `s` slows
//! everything down.

use std::time::Duration;

use az::SaturatingAs;
use wend_term::{
    event::{Key, KeyCode},
    frame::{Area, Rect as Cells},
    style::Style,
    units,
};
use wend_ui::{Animator, Easing, Fixed, Id};

use crate::{
    paint::{Border, Painter},
    palette,
    scene::Scene,
};

/// The most that have a place at once.
const SHOWN: usize = 3;
/// The boxes there are to draw with. One that slides out is still on the screen, so there have to
/// be more of them than have a place.
const SLOTS: usize = SHOWN * 2;
const SLIDE_IN: Duration = Duration::from_millis(220);
const SLIDE_OUT: Duration = Duration::from_millis(180);
const MOVE: Duration = Duration::from_millis(180);
/// How much longer every motion takes in slow motion.
const SLOW: u32 = 6;
/// The columns of a notification that aren't text: the border and a blank on each side.
const PADDING: u16 = 4;
/// The columns between a notification at rest and the right edge.
const MARGIN: u16 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Info,
    Warning,
    Error,
}

impl Kind {
    const fn style(self) -> Style {
        match self {
            Self::Info => palette::OK,
            Self::Warning => palette::WARNING,
            Self::Error => palette::ERROR,
        }
    }

    const fn stays(self) -> Duration {
        Duration::from_secs(match self {
            Self::Info => 3,
            Self::Warning => 5,
            Self::Error => 8,
        })
    }

    /// What the `count`th notification of this kind says. They differ in width and in height, so
    /// that what moves for them does too.
    fn says(self, count: u32) -> &'static [&'static str] {
        let all: [&[&str]; 3] = match self {
            Self::Info => [
                &["saved src/main.rs"],
                &["no diagnostics in this file"],
                &["trusted ~/Projects/wend"],
            ],
            Self::Warning => [
                &["no grammar for zig"],
                &["rust-analyzer is slow to answer"],
                &["the config has a key", "that is bound twice"],
            ],
            Self::Error => [
                &["unknown action `xyz`"],
                &["could not save src/lib.rs:", "permission denied"],
                &["rust-analyzer stopped"],
            ],
        };
        let at: usize = (count % 3).saturating_as();
        all[at]
    }
}

/// Something that was said, whether or not it is on the screen.
#[derive(Debug)]
struct Notice {
    serial: u32,
    kind: Kind,
    lines: &'static [&'static str],
    expires: Duration,
}

impl Notice {
    fn cols(&self) -> u16 {
        let widest = self.lines.iter().map(|line| line.chars().count()).max();
        widest.unwrap_or(0).saturating_as::<u16>() + PADDING
    }

    fn rows(&self) -> u16 {
        self.lines.len().saturating_as::<u16>() + 2
    }

    /// The slide that has all of it past the right edge.
    fn off(&self) -> Fixed {
        Fixed::from_units(i32::from(self.cols() + MARGIN))
    }
}

/// A box on the screen, which shows one notice after the other. The values it moves by are its
/// own and not the notice's, so there are never more of them than there are boxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Free,
    /// Has a place in the stack: `row` is the row it is in or on its way to.
    Shown {
        serial: u32,
        row: i32,
    },
    /// Sliding out, and off the screen at `until`.
    Leaving {
        serial: u32,
        row: i32,
        until: Duration,
    },
}

impl Slot {
    fn serial(self) -> Option<u32> {
        match self {
            Self::Free => None,
            Self::Shown { serial, .. } | Self::Leaving { serial, .. } => Some(serial),
        }
    }
}

/// How far right of its place the box in slot `index` is.
fn slide(index: usize) -> Id {
    Id::new(index.saturating_as::<u32>() * 2)
}

/// The row the box in slot `index` is drawn at, from the top of the stack.
fn top(index: usize) -> Id {
    Id::new(index.saturating_as::<u32>() * 2 + 1)
}

/// When the others move for one that comes or goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    /// At the same time as it slides.
    Together,
    /// Before it slides in, and after it has slid out.
    InTurn,
}

pub(crate) struct Notifications {
    animator: Animator,
    /// The newest first.
    notices: Vec<Notice>,
    slots: [Slot; SLOTS],
    order: Order,
    is_slow: bool,
    said: u32,
}

impl Notifications {
    pub(crate) fn new() -> Self {
        Self {
            animator: Animator::new(),
            notices: Vec::new(),
            slots: [Slot::Free; SLOTS],
            order: Order::Together,
            is_slow: false,
            said: 0,
        }
    }

    fn length(&self, of: Duration) -> Duration {
        if self.is_slow { of * SLOW } else { of }
    }

    /// How long something waits for a motion of `length` that goes before it.
    fn turn(&self, length: Duration) -> Duration {
        match self.order {
            Order::Together => Duration::ZERO,
            Order::InTurn => self.length(length),
        }
    }

    fn say(&mut self, kind: Kind, now: Duration) {
        let notice = Notice {
            serial: self.said,
            kind,
            lines: kind.says(self.said / 3),
            expires: now + kind.stays(),
        };
        self.said += 1;
        self.notices.insert(0, notice);
    }

    fn notice(&self, serial: u32) -> Option<&Notice> {
        self.notices.iter().find(|notice| notice.serial == serial)
    }

    /// Does everything that was due by `now`, each thing at the time it was due, so a step that
    /// comes late ends up where one on time would.
    fn advance(&mut self, now: Duration) {
        while let Some(at) = self.next_event().filter(|&at| at <= now) {
            self.settle(at);
        }
    }

    /// When a box is next off the screen or a notice next expires. One that is sliding out has
    /// nothing left to expire for.
    fn next_event(&self) -> Option<Duration> {
        let is_leaving = |serial| {
            self.slots
                .iter()
                .any(|slot| matches!(slot, Slot::Leaving { serial: held, .. } if *held == serial))
        };
        let expiries = self
            .notices
            .iter()
            .filter(|notice| !is_leaving(notice.serial))
            .map(|notice| notice.expires);
        let exits = self.slots.iter().filter_map(|slot| match slot {
            Slot::Leaving { until, .. } => Some(*until),
            Slot::Free | Slot::Shown { .. } => None,
        });
        expiries.chain(exits).min()
    }

    /// Starts whatever has to start at `at`: first the exits, then the moves of those that stay,
    /// and last the entrances.
    fn settle(&mut self, at: Duration) {
        let mut wanted = [None; SHOWN];
        let newest = self.notices.iter().filter(|notice| notice.expires > at);
        for (place, notice) in wanted.iter_mut().zip(newest) {
            *place = Some(notice.serial);
        }

        let mut has_exits = false;
        for index in 0..SLOTS {
            has_exits |= self.end_or_begin_exit(index, &wanted, at);
        }
        let move_after = if has_exits {
            self.turn(SLIDE_OUT)
        } else {
            Duration::ZERO
        };

        let mut has_moves = false;
        let mut row = 0;
        let mut arriving = [None; SHOWN];
        for (serial, arrival) in wanted.into_iter().flatten().zip(&mut arriving) {
            let held = self
                .slots
                .iter()
                .position(|slot| slot.serial() == Some(serial));
            match held {
                Some(index) => has_moves |= self.keep(index, serial, row, at, move_after),
                None => *arrival = Some((serial, row)),
            }
            row += self
                .notice(serial)
                .map_or(0, |notice| i32::from(notice.rows()));
        }

        let enter_after = if has_moves {
            move_after + self.turn(MOVE)
        } else {
            move_after
        };
        for (serial, row) in arriving.into_iter().flatten() {
            self.enter_slot(serial, row, at, enter_after);
        }

        let slots = self.slots;
        self.notices.retain(|notice| {
            notice.expires > at
                || slots
                    .iter()
                    .any(|slot| slot.serial() == Some(notice.serial))
        });
    }

    /// Frees slot `index` if its box is off the screen, and starts it sliding out if what it shows
    /// is no longer among `wanted`. Returns whether it started.
    fn end_or_begin_exit(&mut self, index: usize, wanted: &[Option<u32>], at: Duration) -> bool {
        match self.slots[index] {
            Slot::Leaving { until, .. } if until <= at => self.slots[index] = Slot::Free,
            Slot::Shown { serial, row } if !wanted.contains(&Some(serial)) => {
                let off = self.notice(serial).map_or(Fixed::ZERO, Notice::off);
                let length = self.length(SLIDE_OUT);
                self.animator
                    .animate(at, slide(index), off, length, Easing::EaseIn);
                self.slots[index] = Slot::Leaving {
                    serial,
                    row,
                    until: at + length,
                };
                return true;
            }
            Slot::Free | Slot::Shown { .. } | Slot::Leaving { .. } => {}
        }
        false
    }

    /// Sends the box in slot `index`, which already shows `serial`, to `row`, and back in if it
    /// was on its way out. Returns whether it has to move to another row.
    fn keep(&mut self, index: usize, serial: u32, row: i32, at: Duration, after: Duration) -> bool {
        let before = match self.slots[index] {
            Slot::Free => return false,
            Slot::Shown { row, .. } => row,
            Slot::Leaving { row: before, .. } => {
                let length = self.length(SLIDE_IN);
                self.animator
                    .animate(at, slide(index), Fixed::ZERO, length, Easing::EaseOut);
                before
            }
        };
        self.slots[index] = Slot::Shown { serial, row };
        if before == row {
            return false;
        }
        let length = self.length(MOVE);
        let to = Fixed::from_units(row);
        self.animator
            .animate_after(at, after, top(index), to, length, Easing::EaseInOut);
        true
    }

    /// Gives `serial` a box to slide in with at `row`, after `after`: a free one, or else the one
    /// that is furthest through sliding out.
    fn enter_slot(&mut self, serial: u32, row: i32, at: Duration, after: Duration) {
        let spare = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| match slot {
                Slot::Free => Some((index, Duration::ZERO)),
                Slot::Leaving { until, .. } => Some((index, *until)),
                Slot::Shown { .. } => None,
            })
            .min_by_key(|&(_, until)| until);
        let Some((index, _)) = spare else {
            return;
        };
        let off = self.notice(serial).map_or(Fixed::ZERO, Notice::off);
        let length = self.length(SLIDE_IN);
        self.animator.set(top(index), Fixed::from_units(row));
        self.animator.set(slide(index), off);
        self.animator.animate_after(
            at,
            after,
            slide(index),
            Fixed::ZERO,
            length,
            Easing::EaseOut,
        );
        self.slots[index] = Slot::Shown { serial, row };
    }

    /// Ends the time of the second newest of those with a place, or of the only one.
    fn end_middle(&mut self, now: Duration) {
        let has_place = |serial| {
            self.slots
                .iter()
                .any(|slot| matches!(slot, Slot::Shown { serial: held, .. } if *held == serial))
        };
        let shown: Vec<u32> = self
            .notices
            .iter()
            .map(|notice| notice.serial)
            .filter(|&serial| has_place(serial))
            .collect();
        let middle = shown.get(1).or_else(|| shown.first());
        if let Some(notice) = self
            .notices
            .iter_mut()
            .find(|notice| Some(&notice.serial) == middle)
        {
            notice.expires = now;
        }
    }

    fn draw_slot(&self, painter: &mut Painter<'_>, area: Cells, index: usize) {
        let held = self.slots[index].serial();
        let Some(notice) = held.and_then(|serial| self.notice(serial)) else {
            return;
        };
        let slide: u16 = self.animator.value(slide(index)).round().saturating_as();
        let top: u16 = self.animator.value(top(index)).round().saturating_as();
        let resting = area.area.cols.saturating_sub(notice.cols() + MARGIN);
        let rect = Cells::new(
            area.col + resting + slide,
            area.row + 1 + top,
            Area::new(notice.cols(), notice.rows()),
        );
        painter.boxed(rect, Border::Rounded, notice.kind.style(), "");
        for (row, line) in (rect.row + 1..).zip(notice.lines) {
            painter.text(rect.col + 2, row, line, notice.kind.style());
        }
    }

    fn draw_help(&self, painter: &mut Painter<'_>, area: Cells) {
        let order = match self.order {
            Order::Together => "the others move while one slides",
            Order::InTurn => "the others move before one slides in and after one slides out",
        };
        let speed = if self.is_slow { "slow" } else { "full speed" };
        let state = format!("{order}, {speed}");
        let lines = [
            (state.as_str(), palette::PLAIN),
            (
                "i info · w warning · e error · b three at once · d end the middle one",
                palette::DIM,
            ),
            ("g change the order · s slow motion", palette::DIM),
        ];
        let first = area.row + area.area.rows.saturating_sub(4);
        for (row, (line, style)) in (first..).zip(lines) {
            painter.text(area.col + 2, row, line, style);
        }
    }
}

impl Scene for Notifications {
    fn name(&self) -> &'static str {
        "notifications"
    }

    fn enter(&mut self, now: Duration) {
        *self = Self::new();
        self.animator.step(now, units::CELL);
        self.say(Kind::Info, now);
        self.settle(now);
    }

    fn key(&mut self, key: Key, now: Duration) {
        self.advance(now);
        match key.code {
            KeyCode::Char('i') => self.say(Kind::Info, now),
            KeyCode::Char('w') => self.say(Kind::Warning, now),
            KeyCode::Char('e') => self.say(Kind::Error, now),
            KeyCode::Char('b') => {
                for kind in [Kind::Error, Kind::Warning, Kind::Info] {
                    self.say(kind, now);
                }
            }
            KeyCode::Char('d') => self.end_middle(now),
            KeyCode::Char('g') => {
                self.order = match self.order {
                    Order::Together => Order::InTurn,
                    Order::InTurn => Order::Together,
                };
            }
            KeyCode::Char('s') => self.is_slow = !self.is_slow,
            _ => return,
        }
        self.settle(now);
    }

    fn step(&mut self, now: Duration, _area: Cells) -> Option<Duration> {
        self.advance(now);
        let moving = self.animator.step(now, units::CELL);
        match (moving, self.next_event()) {
            (Some(moving), Some(event)) => Some(moving.min(event)),
            (moving, event) => moving.or(event),
        }
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        painter.text(area.col + 2, area.row + 1, "notifications", palette::TITLE);
        self.draw_help(painter, area);
        // Those on their way out first, so they are under what takes their place
        let leaving = |index: &usize| matches!(self.slots[*index], Slot::Leaving { .. });
        let shown = |index: &usize| matches!(self.slots[*index], Slot::Shown { .. });
        let order = (0..SLOTS).filter(leaving).chain((0..SLOTS).filter(shown));
        for index in order {
            self.draw_slot(painter, area, index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn ms(milliseconds: u64) -> Duration {
        Duration::from_millis(milliseconds)
    }

    fn area() -> Cells {
        Cells::new(0, 0, Area::new(100, 30))
    }

    fn press(scene: &mut Notifications, key: char, now: Duration) {
        scene.key(Key::new(KeyCode::Char(key)), now);
    }

    /// A scene with nothing in it.
    fn empty() -> Notifications {
        Notifications::new()
    }

    /// What has a place and can be seen at `now`, the newest first, and the row each is drawn
    /// at.
    fn at(scene: &mut Notifications, now: Duration) -> Vec<(Kind, i32)> {
        scene.step(now, area());
        let mut seen = Vec::new();
        for notice in &scene.notices {
            let held = scene.slots.iter().position(
                |slot| matches!(slot, Slot::Shown { serial, .. } if *serial == notice.serial),
            );
            let Some(index) = held else {
                continue;
            };
            if scene.animator.value(slide(index)) < notice.off() {
                seen.push((notice.kind, scene.animator.value(top(index)).round()));
            }
        }
        seen
    }

    #[test]
    fn a_newer_one_goes_on_top_and_the_older_move_down() {
        let mut scene = empty();
        press(&mut scene, 'i', ms(0));
        press(&mut scene, 'w', ms(1000));

        assert_eq!(
            at(&mut scene, ms(2000)),
            [(Kind::Warning, 0), (Kind::Info, 3)]
        );
    }

    #[test]
    fn together_the_gap_closes_while_one_slides_out() {
        let mut scene = empty();
        press(&mut scene, 'e', ms(0));
        press(&mut scene, 'i', ms(100));

        // The info is up at 3100, and is still sliding out at 3200
        at(&mut scene, ms(3110));
        let during = at(&mut scene, ms(3200));

        assert_eq!(during.len(), 1);
        assert!(during[0].1 < 3, "the error is on its way up: {during:?}");
    }

    #[test]
    fn in_turn_the_gap_stays_until_one_has_slid_out() {
        let mut scene = empty();
        press(&mut scene, 'g', ms(0));
        press(&mut scene, 'e', ms(0));
        press(&mut scene, 'i', ms(100));

        assert_eq!(at(&mut scene, ms(3270)), [(Kind::Error, 3)]);
        assert_eq!(at(&mut scene, ms(4000)), [(Kind::Error, 0)]);
    }

    #[test]
    fn in_turn_a_newer_one_waits_for_the_older_to_make_room() {
        let mut scene = empty();
        press(&mut scene, 'g', ms(0));
        press(&mut scene, 'e', ms(0));
        press(&mut scene, 'w', ms(1000));

        assert_eq!(at(&mut scene, ms(1100)).len(), 1, "only the error so far");
        assert_eq!(at(&mut scene, ms(2000)).len(), 2);
    }

    #[test]
    fn one_that_was_pushed_out_comes_back_when_there_is_room() {
        let mut scene = empty();
        press(&mut scene, 'e', ms(0));
        for now in [ms(1000), ms(1500), ms(2000)] {
            press(&mut scene, 'i', now);
        }
        let kinds = |shown: Vec<(Kind, i32)>| shown.into_iter().map(|(kind, _)| kind).collect();

        let full: Vec<Kind> = kinds(at(&mut scene, ms(2500)));
        assert_eq!(full, [Kind::Info, Kind::Info, Kind::Info]);
        let after: Vec<Kind> = kinds(at(&mut scene, ms(4400)));
        assert_eq!(after, [Kind::Info, Kind::Info, Kind::Error]);
    }

    #[test]
    fn a_step_that_comes_late_ends_up_where_steps_on_time_do() {
        let mut on_time = empty();
        let mut late = empty();
        for scene in [&mut on_time, &mut late] {
            press(scene, 'e', ms(0));
            press(scene, 'i', ms(100));
        }

        let mut now = ms(100);
        while now < ms(3190) {
            now = on_time.step(now, area()).unwrap().min(ms(3190));
        }

        assert_eq!(at(&mut late, ms(3190)), at(&mut on_time, ms(3190)));
    }

    #[test]
    fn more_at_once_than_there_are_boxes_still_shows_the_newest_three() {
        let mut scene = empty();
        for count in 0..20 {
            press(&mut scene, 'i', ms(count * 5));
        }
        press(&mut scene, 'e', ms(100));

        assert_eq!(
            at(&mut scene, ms(2000)),
            [(Kind::Error, 0), (Kind::Info, 3), (Kind::Info, 6)]
        );
    }

    #[test]
    fn once_all_are_gone_nothing_is_asked_for() {
        let mut scene = empty();
        press(&mut scene, 'b', ms(0));

        scene.step(ms(60_000), area());

        assert_eq!(scene.step(ms(61_000), area()), None);
        assert!(scene.notices.is_empty());
    }
}
