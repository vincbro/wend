//! Drives `InboxOverlay` with random items, keys, replies, closes, and draws (S-INVARIANTS).

use proptest::prelude::*;
use wend_term::{canvas::Canvas, frame::Frame, theme::Theme};

use super::*;
use crate::{input::key::KeyCode, overlay::Overlay};

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Refresh(bool),
    Close,
    Draw(u16, u16),
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        2 => Just(KeyCode::Enter),
        2 => Just(KeyCode::Esc),
        2 => Just(KeyCode::Backspace),
        5 => prop::sample::select("jkia ".chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
    ];
    prop_oneof![
        6 => code.prop_map(Call::Key),
        2 => any::<bool>().prop_map(Call::Refresh),
        1 => Just(Call::Close),
        2 => (0..100u16, 0..24u16).prop_map(|(cols, rows)| Call::Draw(cols, rows)),
    ]
}

fn sample_items(open: bool) -> Vec<InboxItem> {
    vec![InboxItem {
        id: "q1".into(),
        from: "orchestra".into(),
        status: if open {
            InboxStatus::Open
        } else {
            InboxStatus::Answered
        },
        question: "Should we use Box<[T]>?".into(),
        options: ["Yes".into(), "No".into()].into(),
        multi: false,
        free_text: true,
        selected: if open { Box::default() } else { [0].into() },
        answer: (!open).then(|| "Yes".into()),
    }]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_inbox_overlay_invariants(
        calls in prop::collection::vec(call(), 0..30),
    ) {
        let config = Config::default();
        let mut overlay = InboxOverlay::new(&config).unwrap();
        overlay.open(&sample_items(true));
        let mut requests = Vec::new();

        for call in calls {
            match call {
                Call::Key(code) => {
                    drop(overlay.key_press(Key::new(code), &mut requests));
                    drop(overlay.take_output());
                }
                Call::Refresh(open) => overlay.refresh(&sample_items(open)),
                Call::Close => {
                    drop(overlay.close());
                }
                Call::Draw(cols, rows) => {
                    let area = Area::new(cols, rows);
                    let mut frame = Frame::new(area, None);
                    let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                    overlay.render(Rect::new(0, 0, area), &mut canvas);
                }
            }
            overlay.check_invariants();
        }
    }
}
