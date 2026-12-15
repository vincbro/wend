//! Drives the shell overlay with random calls and checks its invariants after each one
//! (S-INVARIANTS).

use proptest::{collection, prelude::*};

use super::ShellOverlay;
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
    Start(String),
    Print(u64, String),
    Exited(u64, Option<i32>),
    Failed(u64),
    Stop,
    Key(char),
    Render(Area),
}

fn call() -> impl Strategy<Value = Call> {
    let key = prop::sample::select("ijkhlvxd/\n\u{1b}".chars().collect::<Vec<_>>());
    let id = 0..=4u64;
    prop_oneof![
        2 => text_box_fuzz::text().prop_map(Call::Start),
        4 => (id.clone(), text_box_fuzz::text()).prop_map(|(id, text)| Call::Print(id, text)),
        2 => (id.clone(), prop::option::of(0..3i32))
            .prop_map(|(id, status)| Call::Exited(id, status)),
        1 => id.prop_map(Call::Failed),
        1 => Just(Call::Stop),
        4 => key.prop_map(Call::Key),
        2 => text_box_fuzz::area().prop_map(Call::Render),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..30)) {
        let mut overlay = ShellOverlay::new(&Config::default()).unwrap();
        let mut requests = vec![];
        for call in calls {
            match call {
                Call::Start(command) => drop(overlay.start(&command)),
                Call::Print(id, text) => drop(overlay.print(id, &text)),
                Call::Exited(id, status) => overlay.exited(id, status),
                Call::Failed(id) => drop(overlay.failed(id)),
                Call::Stop => drop(overlay.stop()),
                Call::Key(c) => {
                    let code = match c {
                        '\n' => KeyCode::Enter,
                        '\u{1b}' => KeyCode::Esc,
                        c => KeyCode::Char(c),
                    };
                    overlay.key_press(Key::new(code), &mut requests).unwrap();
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
