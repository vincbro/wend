//! Drives the notifications with random calls and checks their invariants after each one
//! (S-INVARIANTS). A plain list of the messages is the model of the history.

use std::{num::NonZeroUsize, time::Duration};

use proptest::{collection, prelude::*};

use super::{MessageKind, Notifications};
use crate::{
    config::{Messages, Motion},
    frame::{Area, Frame, Rect},
    layout::{Canvas, Element},
    text_box::fuzz as text_box_fuzz,
    theme::Theme,
};

/// One public call, with its arguments.
#[derive(Debug, Clone)]
enum Call {
    Push(MessageKind, String),
    Tick(u64),
    Fit(u16),
    TakeWake,
    SetConfig(Messages),
    Render(Area),
}

fn config() -> impl Strategy<Value = Messages> {
    let seconds = || prop_oneof![4 => 0..10u64, 1 => Just(u64::MAX)];
    let motion = prop_oneof![Just(Motion::Together), Just(Motion::InTurn)];
    (1..6usize, seconds(), seconds(), seconds(), motion).prop_map(
        |(history, info_seconds, warning_seconds, error_seconds, motion)| Messages {
            history: NonZeroUsize::new(history).unwrap(),
            info_seconds,
            warning_seconds,
            error_seconds,
            motion,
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
        4 => (kind, text_box_fuzz::text()).prop_map(|(kind, text)| Call::Push(kind, text)),
        3 => prop_oneof![0..500u64, 0..40_000u64].prop_map(Call::Tick),
        1 => (0..100u16).prop_map(Call::Fit),
        1 => Just(Call::TakeWake),
        1 => config().prop_map(Call::SetConfig),
        2 => text_box_fuzz::area().prop_map(Call::Render),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        start in config(),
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
                Call::SetConfig(config) => {
                    kept = config.history.get();
                    notifications.set_messages_config(config);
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
