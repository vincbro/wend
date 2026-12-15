//! Drives the command line overlay with random calls and checks its invariants after each one
//! (S-INVARIANTS).

use proptest::{collection, prelude::*};

use super::CommandLine;
use crate::{
    config::Config,
    frame::{Area, Frame, Rect},
    input::key::{Key, KeyCode},
    layout::Canvas,
    overlay::Overlay,
    text_box::fuzz as text_box_fuzz,
    theme::Theme,
};

#[derive(Debug, Clone)]
enum Call {
    Open,
    Key(char),
    Render(Area),
}

fn call() -> impl Strategy<Value = Call> {
    let key = prop::sample::select("qwhjkl :!\n\u{1b}".chars().collect::<Vec<_>>());
    prop_oneof![
        2 => Just(Call::Open),
        8 => key.prop_map(Call::Key),
        2 => text_box_fuzz::area().prop_map(Call::Render),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..30)) {
        let mut overlay = CommandLine::new(&Config::default()).unwrap();
        let mut requests = vec![];
        for call in calls {
            match call {
                Call::Open => overlay.open(),
                Call::Key(c) => {
                    let code = match c {
                        '\n' => KeyCode::Enter,
                        '\u{1b}' => KeyCode::Esc,
                        c => KeyCode::Char(c),
                    };
                    drop(overlay.key_press(Key::new(code), &mut requests));
                }
                Call::Render(area) => {
                    let mut frame = Frame::new(area, None);
                    let all = Rect::new(0, 0, area);
                    let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                    canvas.child(&mut overlay, all);
                }
            }
            overlay.check_invariants();
        }
    }
}
