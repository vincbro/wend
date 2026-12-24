//! Drives `QuickNoteOverlay` with random keys, opens, closes, and draws (S-INVARIANTS).

use proptest::prelude::*;
use wend_term::{canvas::Canvas, frame::Frame, theme::Theme};

use super::*;
use crate::{input::key::KeyCode, overlay::Overlay};

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Reopen,
    Close,
    Draw(u16, u16),
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        2 => Just(KeyCode::Enter),
        2 => Just(KeyCode::Esc),
        2 => Just(KeyCode::Backspace),
        5 => prop::sample::select("ijka ".chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
    ];
    prop_oneof![
        6 => code.prop_map(Call::Key),
        1 => Just(Call::Reopen),
        1 => Just(Call::Close),
        2 => (0..100u16, 0..24u16).prop_map(|(cols, rows)| Call::Draw(cols, rows)),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_quick_note_overlay_invariants(
        calls in prop::collection::vec(call(), 0..30),
    ) {
        let config = Config::default();
        let mut overlay = QuickNoteOverlay::new(&config).unwrap();
        overlay.open("src/main.rs", 1, 3, "fn main() {}");
        let mut requests = Vec::new();

        for call in calls {
            match call {
                Call::Key(code) => {
                    drop(overlay.key_press(Key::new(code), &mut requests));
                    drop(overlay.take_submitted());
                }
                Call::Reopen => overlay.open("src/lib.rs", 5, 10, "pub fn hi() {}"),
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
