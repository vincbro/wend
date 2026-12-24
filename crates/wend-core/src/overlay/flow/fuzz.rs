//! Drives `FlowOverlay` with random keys, opens, closes, and draws (S-INVARIANTS).

use proptest::prelude::*;
use wend_term::{
    canvas::Canvas,
    frame::{Area, Frame},
    theme::Theme,
};

use super::*;
use crate::{input::key::KeyCode, overlay::Overlay};

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Reopen(OrchestraFlow),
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
        6 => code.prop_map(Call::Key),
        1 => prop_oneof![Just(OrchestraFlow::Ask), Just(OrchestraFlow::Ideas), Just(OrchestraFlow::StartWork)].prop_map(Call::Reopen),
        1 => Just(Call::Close),
        2 => (0..100u16, 0..24u16).prop_map(|(cols, rows)| Call::Draw(cols, rows)),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_flow_overlay_invariants(
        calls in prop::collection::vec(call(), 0..30),
    ) {
        let config = Config::default();
        let mut overlay = FlowOverlay::new(&config).unwrap();
        overlay.open(OrchestraFlow::Ideas);
        let mut requests = Vec::new();

        for call in calls {
            match call {
                Call::Key(code) => {
                    drop(overlay.key_press(Key::new(code), &mut requests));
                    let _ = overlay.take_picked();
                }
                Call::Reopen(flow) => overlay.open(flow),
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
