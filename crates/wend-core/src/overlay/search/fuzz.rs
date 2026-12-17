//! Drives the search overlay with random calls and checks its invariants after each one
//! (S-INVARIANTS).

use proptest::{collection, prelude::*};

use super::SearchOverlay;
use crate::{
    config::Config,
    frame::{Area, Frame, Rect},
    input::{
        action::SearchKind,
        key::{Key, KeyCode},
    },
    layout::Canvas,
    overlay::Overlay,
    text_box::fuzz as text_box_fuzz,
    theme::Theme,
};

#[derive(Debug, Clone)]
enum Call {
    Open(SearchKind),
    Found(u64, String),
    Failed(u64),
    Key(char),
    Render(Area),
}

fn call() -> impl Strategy<Value = Call> {
    let kind = prop_oneof![Just(SearchKind::Files), Just(SearchKind::Text)];
    let key = prop::sample::select("ijkhlvxa\n\u{1b}".chars().collect::<Vec<_>>());
    let id = 0..=4u64;
    prop_oneof![
        2 => kind.prop_map(Call::Open),
        3 => (id.clone(), text_box_fuzz::text()).prop_map(|(id, text)| Call::Found(id, text)),
        1 => id.prop_map(Call::Failed),
        6 => key.prop_map(Call::Key),
        2 => text_box_fuzz::area().prop_map(Call::Render),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..30)) {
        let mut overlay = SearchOverlay::new(&Config::default()).unwrap();
        let mut requests = vec![];
        for call in calls {
            match call {
                Call::Open(kind) => {
                    overlay.open(kind);
                    drop(overlay.take_output());
                }
                Call::Found(id, text) => {
                    let _ = overlay.found(id, &text, &mut requests);
                }
                Call::Failed(id) => overlay.failed(id),
                Call::Key(c) => {
                    let code = match c {
                        '\n' => KeyCode::Enter,
                        '\u{1b}' => KeyCode::Esc,
                        c => KeyCode::Char(c),
                    };
                    overlay.key_press(Key::new(code), &mut requests).unwrap();
                    drop(overlay.take_output());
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
