//! Drives the slides with random calls and checks their invariants after each one (S-INVARIANTS).

use std::time::Duration;

use proptest::{collection, prelude::*};

use super::{Shown, Slides};
use crate::{
    config::{Animation, Config, Millis},
    frame::{Area, Cell, CellPosition, Frame, Grapheme, Rect},
    layout::{Canvas, Element, Fit, Layout},
    text_box::fuzz as text_box_fuzz,
    theme::Theme,
};

/// A box that floats over the middle of the screen, with the cursor in it.
struct Window;

impl Element for Window {
    fn layout(&self) -> Layout {
        Layout::Float(Fit::FILL)
    }

    fn is_dirty(&self) -> bool {
        false
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let cell = Cell {
            grapheme: Grapheme::from_char('w'),
            ..Cell::default()
        };
        let spots = (rect.row..rect.row.saturating_add(rect.area.rows)).flat_map(|row| {
            (rect.col..rect.col.saturating_add(rect.area.cols))
                .map(move |col| CellPosition::new(col, row))
        });
        for spot in spots {
            canvas.write(spot, cell);
        }
        canvas.set_cursor(CellPosition::new(rect.col, rect.row));
    }
}

#[derive(Debug, Clone)]
enum Call {
    Draw(Shown, Area),
    Close(Shown, usize),
    Tick(u64),
    Times(u64, u64),
    TakeWake,
}

fn shown() -> impl Strategy<Value = Shown> {
    prop_oneof![Just(Shown::Command), Just(Shown::Shell), Just(Shown::Trust)]
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        4 => (shown(), text_box_fuzz::area()).prop_map(|(shown, area)| Call::Draw(shown, area)),
        3 => (shown(), 0..4usize).prop_map(|(shown, depth)| Call::Close(shown, depth)),
        3 => prop_oneof![0..200u64, 0..5_000u64].prop_map(Call::Tick),
        1 => (prop_oneof![Just(0u64), 1..300u64], prop_oneof![Just(0u64), 1..300u64])
            .prop_map(|(open, close)| Call::Times(open, close)),
        1 => Just(Call::TakeWake),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..40)) {
        let mut slides = Slides::new(Config::default().animation);
        let mut now = Duration::ZERO;
        for call in calls {
            match call {
                Call::Draw(shown, area) => {
                    let mut frame = Frame::new(area, None);
                    let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                    slides.begin(area);
                    slides.draw(shown, &mut canvas, |canvas| {
                        canvas.child(&mut Window, Rect::new(0, 0, area));
                    });
                    slides.draw_ghosts(0, usize::MAX, &mut canvas);
                    slides.end();
                }
                Call::Close(shown, depth) => slides.closed(shown, depth),
                Call::Tick(after) => {
                    now += Duration::from_millis(after);
                    slides.tick(now);
                }
                Call::Times(open, close) => slides.set_animation(Animation {
                    open: Millis::new(open),
                    close: Millis::new(close),
                    ..Config::default().animation
                }),
                Call::TakeWake => {
                    if let Some(wake) = slides.next_wake() {
                        prop_assert!(wake > now, "it asks for a time to come");
                    }
                }
            }
            slides.check_invariants();
        }
    }
}
