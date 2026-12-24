//! Drives `PreviewPane` with random focus toggles, keys, text updates, and draws (S-INVARIANTS).

use proptest::prelude::*;
use wend_term::{canvas::Canvas, frame::Frame, theme::Theme};

use super::*;

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    ToggleFocus,
    SetText(String, String),
    CloseFind,
    Draw(u16, u16),
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        2 => Just(KeyCode::Tab),
        2 => Just(KeyCode::Esc),
        4 => prop::sample::select("ijk/n ".chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
    ];
    prop_oneof![
        6 => code.prop_map(Call::Key),
        2 => Just(Call::ToggleFocus),
        2 => (
            prop_oneof![Just(String::new()), Just("a.rs".to_owned())],
            prop_oneof![Just(String::new()), Just("line 1\nline 2\n".to_owned())],
        ).prop_map(|(label, text)| Call::SetText(label, text)),
        1 => Just(Call::CloseFind),
        2 => (0..160u16, 0..40u16).prop_map(|(cols, rows)| Call::Draw(cols, rows)),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_preview_pane_invariants(
        calls in prop::collection::vec(call(), 0..30),
    ) {
        let config = Config::default();
        let mut pane = PreviewPane::new(&config, "empty").unwrap();
        let mut left = TextBox::new(Rect::new(0, 0, Area::new(0, 0)), &config, Target::TextBox).unwrap();
        let mut requests = Vec::new();

        for call in calls {
            match call {
                Call::Key(code) => {
                    let _ = pane.key_press(Key::new(code), &mut requests);
                }
                Call::ToggleFocus => pane.toggle_focus(),
                Call::SetText(label, text) => pane.set_text(&label, &text),
                Call::CloseFind => pane.close_find(),
                Call::Draw(cols, rows) => {
                    let area = Area::new(cols, rows);
                    let mut frame = Frame::new(area, None);
                    let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                    pane.render_two_windows(Rect::new(0, 0, area), "Left", None, &mut left, &mut canvas);
                }
            }
            pane.check_invariants();
        }
    }
}
