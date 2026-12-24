//! Drives `PermissionOverlay` with random queued requests, keys, closes, and draws (S-INVARIANTS).

use std::path::Path;

use proptest::prelude::*;
use wend_harness::{InputKind, InputOption, OptionKind, Orchestra, Task};
use wend_term::{
    canvas::Canvas,
    frame::{Area, Frame},
    theme::Theme,
};

use super::*;
use crate::overlay::Overlay;

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Enqueue(u8),
    Close,
    Draw(u16, u16),
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        3 => Just(KeyCode::Enter),
        2 => Just(KeyCode::Esc),
        4 => prop::sample::select("jki ".chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
    ];
    prop_oneof![
        5 => code.prop_map(Call::Key),
        2 => (0..4u8).prop_map(Call::Enqueue),
        1 => Just(Call::Close),
        2 => (0..100u16, 0..24u16).prop_map(|(cols, rows)| Call::Draw(cols, rows)),
    ]
}

fn sample_run_id() -> RunId {
    let mut orchestra = Orchestra::new();
    let mut effects = Vec::new();
    orchestra.submit("agy", Task::new("p", Path::new(".")), &mut effects)
}

fn sample_request(index: u8) -> InputRequest {
    InputRequest {
        id: format!("req-{index}").into(),
        prompt: format!("Edit file-{index}.rs").into(),
        kind: InputKind::Edit,
        options: [
            InputOption {
                id: "allow".into(),
                label: "Allow once".into(),
                kind: OptionKind::AllowOnce,
            },
            InputOption {
                id: "reject".into(),
                label: "Reject".into(),
                kind: OptionKind::RejectOnce,
            },
        ]
        .into(),
    }
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_permission_overlay_invariants(
        calls in prop::collection::vec(call(), 0..30),
    ) {
        let config = Config::default();
        let mut overlay = PermissionOverlay::new(&config).unwrap();
        let run = sample_run_id();
        overlay.open(run, sample_request(0));
        let mut requests = Vec::new();

        for call in calls {
            match call {
                Call::Key(code) => {
                    drop(overlay.key_press(Key::new(code), &mut requests));
                    drop(overlay.take_output());
                }
                Call::Enqueue(index) => overlay.open(run, sample_request(index)),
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
