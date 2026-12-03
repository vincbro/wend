//! Drives a status bar with random facts and sizes and checks its invariants after each
//! (S-INVARIANTS).

use proptest::{collection, prelude::*};

use super::{Facts, StatusBar};
use crate::{
    frame::{Area, Frame, Rect},
    input::Mode,
    layout::{Canvas, Element},
    text_box::fuzz as text_box_fuzz,
};

proptest! {
    #[test]
    fn no_sequence_of_facts_breaks_the_invariants(
        calls in collection::vec(
            (
                text_box_fuzz::area(),
                text_box_fuzz::text(),
                any::<bool>(),
                prop::option::of(text_box_fuzz::text()),
                (1..200usize, 1..200usize, 1..200usize),
            ),
            0..12,
        ),
    ) {
        let mut status_bar = StatusBar::new();
        for (area, name, is_unsaved, language, (line, column, lines)) in calls {
            status_bar.update(Facts {
                mode: Mode::Normal,
                name: &name,
                is_unsaved,
                language: language.as_deref(),
                line,
                column,
                lines,
            });
            status_bar.check_invariants();
            let area = Area::new(area.cols, area.rows.min(1));
            let mut frame = Frame::new(area, None);
            let all = Rect::new(0, 0, area);
            Canvas::root(&mut frame).child(&mut status_bar, all);
            prop_assert!(!status_bar.is_dirty(), "a draw leaves it clean");
        }
    }
}
