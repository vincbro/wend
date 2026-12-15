//! Drives the window of the servers with random calls and checks its invariants after each one
//! (S-INVARIANTS).

use std::{iter, path::Path};

use proptest::{collection, prelude::*};

use super::ServersOverlay;
use crate::{
    config::Config,
    frame::{Area, Frame, Rect},
    input::key::{Key, KeyCode},
    layout::Canvas,
    overlay::Overlay,
    server::ServerKey,
    text_box::fuzz as text_box_fuzz,
    theme::Theme,
};

#[derive(Debug, Clone)]
enum Call {
    Open,
    List(usize, String),
    TakeAndShow(String),
    Append(String),
    Key(char),
    Render(Area),
}

fn call() -> impl Strategy<Value = Call> {
    let key = prop::sample::select("ijkhlvxd/\n\u{1b}".chars().collect::<Vec<_>>());
    prop_oneof![
        1 => Just(Call::Open),
        2 => (0..4usize, text_box_fuzz::text()).prop_map(|(count, text)| Call::List(count, text)),
        2 => text_box_fuzz::text().prop_map(Call::TakeAndShow),
        2 => text_box_fuzz::text().prop_map(Call::Append),
        4 => key.prop_map(Call::Key),
        2 => text_box_fuzz::area().prop_map(Call::Render),
    ]
}

fn server() -> ServerKey {
    ServerKey {
        name: "ra".into(),
        root: Path::new("/p").into(),
    }
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..30)) {
        let mut overlay = ServersOverlay::new(&Config::default()).unwrap();
        let mut requests = vec![];
        for call in calls {
            match call {
                Call::Open => overlay.open(),
                Call::List(count, text) => {
                    overlay.list(&text, iter::repeat_with(server).take(count));
                }
                Call::TakeAndShow(text) => {
                    if let Some(key) = overlay.take_wanted() {
                        overlay.show_log(key, &text);
                    }
                }
                Call::Append(text) => {
                    let lines = text.lines().count();
                    let _ = overlay.append(&server(), &text, lines);
                }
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
