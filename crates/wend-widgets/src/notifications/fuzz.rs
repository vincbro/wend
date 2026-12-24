//! Drives the notifications with random calls and checks their invariants after each one
//! (S-INVARIANTS). A plain list of the messages is the model of the history.

use std::{num::NonZeroUsize, time::Duration};

use proptest::{collection, prelude::*};
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Frame, Rect},
    testing,
    theme::Theme,
};

use super::{MessageKind, Motion, Notifications, Settings};

/// One public call, with its arguments.
#[derive(Debug, Clone)]
#[allow(
    clippy::large_enum_variant,
    reason = "a test's calls are built one at a time, so their size costs nothing"
)]
enum Call {
    Push(MessageKind, String),
    Tick(u64),
    Fit(u16),
    TakeWake,
    SetSettings(Settings),
    Render(Area),
}

/// How the messages behave. Any time may be none, and a motion of none is no motion.
fn settings() -> impl Strategy<Value = Settings> {
    let millis = || prop_oneof![1 => Just(0u64), 4 => 1..400u64].prop_map(Duration::from_millis);
    let stays = || prop_oneof![4 => 0..10u64, 1 => Just(u64::MAX)].prop_map(Duration::from_secs);
    let motion = prop_oneof![Just(Motion::Together), Just(Motion::InTurn)];
    let moves = (millis(), millis(), millis());
    (1..6usize, stays(), stays(), stays(), motion, moves).prop_map(
        |(history, info, warning, error, motion, (slide_in, slide_out, shift))| Settings {
            history: NonZeroUsize::new(history).unwrap(),
            info,
            warning,
            error,
            motion,
            slide_in,
            slide_out,
            shift,
        },
    )
}

fn call() -> impl Strategy<Value = Call> {
    let kind = prop_oneof![
        Just(MessageKind::Error),
        Just(MessageKind::Info),
        Just(MessageKind::Warning)
    ];
    prop_oneof![
        4 => (kind, testing::text()).prop_map(|(kind, text)| Call::Push(kind, text)),
        3 => prop_oneof![0..500u64, 0..40_000u64].prop_map(Call::Tick),
        1 => (0..100u16).prop_map(Call::Fit),
        1 => Just(Call::TakeWake),
        1 => settings().prop_map(Call::SetSettings),
        2 => testing::area().prop_map(Call::Render),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        start in settings(),
        calls in collection::vec(call(), 0..40),
    ) {
        let mut notifications = Notifications::new(start);
        let mut kept = start.history.get();
        let mut model: Vec<String> = vec![];
        for call in calls {
            match call {
                Call::Push(kind, text) => {
                    notifications.push(kind, &text);
                    model.push(text);
                }
                Call::Tick(after) => {
                    notifications.tick(notifications.now + Duration::from_millis(after));
                }
                Call::Fit(cols) => notifications.fit(cols),
                Call::TakeWake => {
                    if let Some(wake) = notifications.next_wake() {
                        prop_assert!(wake > notifications.now, "it asks for a time to come");
                    }
                }
                Call::SetSettings(settings) => {
                    kept = settings.history.get();
                    notifications.set_settings(settings);
                }
                Call::Render(area) => {
                    let mut frame = Frame::new(area, None);
                    let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                    notifications.render(Rect::new(0, 0, area), &mut canvas);
                }
            }
            model.drain(..model.len().saturating_sub(kept));
            notifications.check_invariants();
            let history: Vec<_> = notifications.history().map(|(_, text)| text).collect();
            prop_assert_eq!(history, model.iter().map(String::as_str).collect::<Vec<_>>());
        }
    }
}
