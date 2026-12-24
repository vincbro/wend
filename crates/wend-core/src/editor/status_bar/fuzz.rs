//! Drives a status bar with random facts, sizes and times and checks its invariants after each
//! (S-INVARIANTS).

use std::time::Duration;

use proptest::{collection, prelude::*};
use wend_term::{
    canvas::Canvas,
    frame::{Area, Frame, Rect},
    testing,
    theme::Theme,
};
use wend_text::Mode;

use super::{Facts, StatusBar};
use crate::server::ServerState;

proptest! {
    #[test]
    fn no_sequence_of_facts_breaks_the_invariants(
        calls in collection::vec(
            (
                (testing::area(), 0..2000u64),
                testing::text(),
                any::<bool>(),
                prop::option::of(testing::text()),
                (1..200usize, 1..200usize, 1..200usize),
                (
                    prop::option::of((testing::text(), any::<bool>())),
                    0..3usize,
                    0..3usize,
                    prop::option::of(testing::text()),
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
