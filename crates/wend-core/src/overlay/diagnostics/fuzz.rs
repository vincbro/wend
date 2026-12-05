//! Drives the window of diagnostics with random calls and checks its invariants after each one
//! (S-INVARIANTS).

use proptest::{collection, prelude::*};

use super::{DiagnosticsOverlay, Entry, Listed};
use crate::{
    config::Config,
    frame::{Area, Frame, Rect},
    input::key::{Key, KeyCode},
    layout::Canvas,
    overlay::Overlay,
    text_box::fuzz as text_box_fuzz,
};

#[derive(Debug, Clone)]
enum Call {
    Open(bool),
    List(String, usize),
    GoTo(usize),
    Key(char),
    Take,
    Render(Area),
}

fn call() -> impl Strategy<Value = Call> {
    let key = prop::sample::select("ijkhlvxd/\n\u{1b}".chars().collect::<Vec<_>>());
    prop_oneof![
        1 => any::<bool>().prop_map(Call::Open),
        2 => (text_box_fuzz::text(), 0..5usize)
            .prop_map(|(text, count)| Call::List(text, count)),
        1 => (0..6usize).prop_map(Call::GoTo),
        4 => key.prop_map(Call::Key),
        1 => Just(Call::Take),
        2 => text_box_fuzz::area().prop_map(Call::Render),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..30)) {
        let mut overlay = DiagnosticsOverlay::new(&Config::default()).unwrap();
        let mut requests = vec![];
        for call in calls {
            match call {
                Call::Open(is_line) => {
                    overlay.open(if is_line { Listed::Line(0) } else { Listed::File });
                }
                Call::List(text, count) => {
                    let entries = (0..count).map(|line| Entry { line, range: 0..0 });
                    overlay.list(&text, entries.collect());
                }
                Call::GoTo(at) => overlay.go_to_entry(at),
                Call::Key(c) => {
                    let code = match c {
                        '\n' => KeyCode::Enter,
                        '\u{1b}' => KeyCode::Esc,
                        c => KeyCode::Char(c),
                    };
                    overlay.key_press(Key::new(code), &mut requests).unwrap();
                }
                Call::Take => drop(overlay.take_wanted()),
                Call::Render(area) => {
                    let mut frame = Frame::new(area, None);
                    let all = Rect::new(0, 0, area);
                    Canvas::root(&mut frame).child(&mut overlay, all);
                }
            }
            overlay.check_invariants();
        }
    }
}
