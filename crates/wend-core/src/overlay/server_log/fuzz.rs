//! Drives the log of a server with random calls and checks its invariants after each one
//! (S-INVARIANTS).

use std::path::Path;

use proptest::{collection, prelude::*};
use wend_term::{
    canvas::Canvas,
    frame::{Area, Frame, Rect},
    testing,
    theme::Theme,
};

use super::ServerLogOverlay;
use crate::{
    config::Config,
    input::key::{Key, KeyCode},
    overlay::Overlay,
    server::ServerKey,
};

#[derive(Debug, Clone)]
enum Call {
    Fill(String),
    Append(String),
    Key(char),
    Render(Area),
}

fn call() -> impl Strategy<Value = Call> {
    let key = prop::sample::select("ijkhlvxd/\n\u{1b}".chars().collect::<Vec<_>>());
    prop_oneof![
        1 => testing::text().prop_map(Call::Fill),
        2 => testing::text().prop_map(Call::Append),
        4 => key.prop_map(Call::Key),
        2 => testing::area().prop_map(Call::Render),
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
        let mut overlay = ServerLogOverlay::new(&Config::default()).unwrap();
        let mut requests = vec![];
        for call in calls {
            match call {
                Call::Fill(text) => overlay.fill(server(), &text),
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
