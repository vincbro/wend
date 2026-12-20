//! Drives a hover box with random calls and checks its invariants after each one (S-INVARIANTS).

use proptest::{collection, prelude::*};

use super::HoverBox;
use crate::{
    config::{Config, Target},
    frame::{Area, Content, Frame, Rect},
    input::key::{Key, KeyCode},
    layout::Canvas,
    text_box::fuzz as text_box_fuzz,
    theme::Theme,
};

#[derive(Debug, Clone)]
enum Call {
    Set(String),
    Focus(bool),
    Key(char),
    Render(Rect),
}

fn call() -> impl Strategy<Value = Call> {
    let key = prop::sample::select("ijkhlvxd/\n\u{1b}".chars().collect::<Vec<_>>());
    prop_oneof![
        3 => text_box_fuzz::text().prop_map(Call::Set),
        2 => any::<bool>().prop_map(Call::Focus),
        4 => key.prop_map(Call::Key),
        3 => text_box_fuzz::rect().prop_map(Call::Render),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..30)) {
        let mut hover = HoverBox::new(&Config::default(), Target::TextBox).unwrap();
        let mut requests = vec![];
        for call in calls {
            match call {
                Call::Set(text) => hover.set(&text, &[], Content::Border),
                Call::Focus(focused) => hover.set_focused(focused),
                Call::Key(c) => {
                    let code = match c {
                        '\n' => KeyCode::Enter,
                        '\u{1b}' => KeyCode::Esc,
                        c => KeyCode::Char(c),
                    };
                    hover.key_press(Key::new(code), &mut requests);
                }
                Call::Render(bounds) => {
                    let area = Area::new(
                        bounds.col.saturating_add(bounds.area.cols).min(150),
                        bounds.row.saturating_add(bounds.area.rows).min(40),
                    );
                    let mut frame = Frame::new(area, None);
                    let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                    hover.render(bounds, &mut canvas);
                }
            }
            hover.check_invariants();
        }
    }
}
