//! Drives a status bar with random facts, sizes and times and checks its invariants after each
//! (S-INVARIANTS).

use std::time::Duration;

use proptest::{collection, prelude::*};

use super::{Facts, StatusBar};
use crate::{
    frame::{Area, Frame, Rect},
    input::Mode,
    layout::Canvas,
    server::ServerState,
    text_box::fuzz as text_box_fuzz,
    theme::Theme,
};

proptest! {
    #[test]
    fn no_sequence_of_facts_breaks_the_invariants(
        calls in collection::vec(
            (
                (text_box_fuzz::area(), 0..2000u64),
                text_box_fuzz::text(),
                any::<bool>(),
                prop::option::of(text_box_fuzz::text()),
                (1..200usize, 1..200usize, 1..200usize),
                (
                    prop::option::of((text_box_fuzz::text(), any::<bool>())),
                    0..3usize,
                    0..3usize,
                    prop::option::of(text_box_fuzz::text()),
                ),
            ),
            0..12,
        ),
    ) {
        let mut status_bar = StatusBar::new();
        for (
            (area, millis),
            name,
            is_unsaved,
            language,
            (line, column, lines),
            (server, errors, warnings, harness),
        ) in calls
        {
            let server = server.map(|(task, is_busy)| {
                let state = if is_busy {
                    ServerState::Busy {
                        task: task.into(),
                        percent: None,
                    }
                } else {
                    ServerState::Ready
                };
                ("ra", state)
            });
            status_bar.update(&Facts {
                mode: Mode::Normal,
                name: &name,
                is_unsaved,
                saving: (millis % 2 == 0).then(|| u16::try_from(millis % 30).unwrap_or(0)),
                language: language.as_deref(),
                line,
                column,
                lines,
                server: server.as_ref().map(|(name, state)| (*name, state)),
                errors,
                warnings,
                harness: harness.as_deref(),
            });
            status_bar.check_invariants();
            status_bar.tick(Duration::from_millis(millis));
            status_bar.check_invariants();
            let area = Area::new(area.cols, area.rows.min(1));
            let mut frame = Frame::new(area, None);
            let all = Rect::new(0, 0, area);
            let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
            status_bar.render(all, &mut wend_ui::Layout::new(), &mut canvas);
            status_bar.check_invariants();
            prop_assert!(!status_bar.is_dirty(), "a draw leaves it clean");
        }
    }
}
