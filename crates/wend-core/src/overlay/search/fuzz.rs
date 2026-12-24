//! Drives the search overlay with random calls and checks its invariants after each one
//! (S-INVARIANTS).

use std::time::Duration;

use proptest::{collection, prelude::*};
use wend_syntax::Highlighter;
use wend_term::{
    canvas::Canvas,
    frame::{Area, Frame, Rect},
    testing,
    theme::Theme,
};
use wend_text::buffer::Buffer;

use super::SearchOverlay;
use crate::{
    config::Config,
    input::{
        action::SearchKind,
        key::{Key, KeyCode},
    },
    overlay::Overlay,
};

#[derive(Debug, Clone)]
enum Call {
    Open(SearchKind),
    Found(u64, String),
    Failed(u64),
    Key(char),
    Render(Area),
    Tick(u64),
    TakePreviewRequest,
    ShowPreview(u64, String),
}

fn call() -> impl Strategy<Value = Call> {
    let kind = prop_oneof![Just(SearchKind::Files), Just(SearchKind::Text)];
    let key = prop::sample::select("ijkhlvxa\n\t\u{1b}".chars().collect::<Vec<_>>());
    let id = 0..=4u64;
    prop_oneof![
        2 => kind.prop_map(Call::Open),
        3 => (id.clone(), testing::text()).prop_map(|(id, text)| Call::Found(id, text)),
        1 => id.prop_map(Call::Failed),
        6 => key.prop_map(Call::Key),
        2 => testing::area().prop_map(Call::Render),
        // Wide enough for a preview, which the areas of a text box mostly aren't
        2 => (118..200u16, 0..40u16).prop_map(|(cols, rows)| Call::Render(Area::new(cols, rows))),
        2 => (0..400u64).prop_map(Call::Tick),
        1 => Just(Call::TakePreviewRequest),
        2 => (0..=6u64, testing::text()).prop_map(|(id, text)| Call::ShowPreview(id, text)),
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
                        '\t' => KeyCode::Tab,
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
                Call::Tick(ms) => overlay.tick(Duration::from_millis(ms)),
                Call::TakePreviewRequest => drop(overlay.take_preview_request()),
                Call::ShowPreview(id, text) => {
                    overlay.show_preview(id, Buffer::from(text.as_str()), Highlighter::new());
                }
            }
            overlay.check_invariants();
        }
    }
}
