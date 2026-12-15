//! Drives an input box with random calls and checks its invariants after each one (S-INVARIANTS).

use proptest::{collection, prelude::*};

use super::InputBox;
use crate::{
    config::{Config, Target},
    frame::{Area, Frame, Rect},
    input::{
        Mode,
        action::OverlayKind,
        key::{Key, KeyCode},
    },
    layout::Canvas,
    text_box::fuzz as text_box_fuzz,
    theme::Theme,
};

#[derive(Debug, Clone)]
enum Call {
    Key(char),
    Mode(Mode),
    Clear,
    Render(Area),
}

fn call() -> impl Strategy<Value = Call> {
    let key = prop::sample::select("a漢é\n\u{1b}hjkl".chars().collect::<Vec<_>>());
    let mode = prop_oneof![Just(Mode::Normal), Just(Mode::Select), Just(Mode::Insert)];
    prop_oneof![
        8 => key.prop_map(Call::Key),
        2 => mode.prop_map(Call::Mode),
        1 => Just(Call::Clear),
        2 => text_box_fuzz::area().prop_map(Call::Render),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..30)) {
        let mut input = InputBox::new(&Config::default(), Target::Overlay(OverlayKind::Command), ": ").unwrap();
        let mut requests = vec![];
        for call in calls {
            match call {
                Call::Key(c) => {
                    let code = match c {
                        '\n' => KeyCode::Enter,
                        '\u{1b}' => KeyCode::Esc,
                        c => KeyCode::Char(c),
                    };
                    input.key_press(Key::new(code), &mut requests);
                }
                Call::Mode(mode) => input.set_mode(mode),
                Call::Clear => input.clear(),
                Call::Render(area) => {
                    let mut frame = Frame::new(area, None);
                    let all = Rect::new(0, 0, area);
                    let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                    canvas.child(&mut input, all);
                }
            }
            input.check_invariants();
            // An InputBox is always at most one line
            prop_assert!(!input.to_text().contains('\n'));
        }
    }
}
