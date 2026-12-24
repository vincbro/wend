use proptest::prelude::*;
use wend_term::{canvas::Canvas, frame::Frame, theme::Theme};

use super::*;
use crate::{input::key::KeyCode, overlay::Overlay};

/// Titles and what they preview, with the awkward ones: wide glyphs, a combining mark, a long one.
const ENTRIES: [(&str, &str); 4] = [
    ("Add the import", "@@ line 1\n+use a::b;"),
    ("漢字 e\u{301} fix", "@@ line 3\n-x\n+y"),
    (
        "A very long title that is sure to wrap in a narrow window of the editor",
        "",
    ),
    ("Nothing to show", "wend can't do this one yet: a command"),
];

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Fill(usize),
    Reopen,
    Draw(u16, u16),
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        3 => Just(KeyCode::Enter),
        4 => Just(KeyCode::Char('j')),
        3 => Just(KeyCode::Char('k')),
        1 => Just(KeyCode::Esc),
        3 => prop::sample::select("ioOdGghlvx/:nNp ".chars().collect::<Vec<_>>())
            .prop_map(KeyCode::Char),
    ];
    prop_oneof![
        8 => code.prop_map(Call::Key),
        2 => (0..=ENTRIES.len()).prop_map(Call::Fill),
        1 => Just(Call::Reopen),
        2 => (0..90_u16, 0..30_u16).prop_map(|(cols, rows)| Call::Draw(cols, rows)),
    ]
}

fn fill(overlay: &mut ActionsOverlay, count: usize) {
    let titles: Vec<&str> = ENTRIES[..count].iter().map(|(title, _)| *title).collect();
    let previews = ENTRIES[..count]
        .iter()
        .map(|(_, text)| (*text).into())
        .collect();
    overlay.fill(&titles.join("\n"), &[], previews);
}

proptest! {
    #[test]
    fn a_pick_is_the_entry_the_cursor_is_on_and_its_preview_is_shown(
        calls in prop::collection::vec(call(), 0..40),
    ) {
        let mut overlay = ActionsOverlay::new(&Config::default()).unwrap();
        overlay.open();
        let mut count = 0;
        let mut requests = vec![];

        for call in calls {
            match call {
                Call::Key(code) => {
                    overlay.key_press(Key::new(code), &mut requests).unwrap();
                    if let Some(at) = overlay.take_wanted() {
                        prop_assert!(at < count, "only an entry there is can be picked");
                        prop_assert_eq!(at, overlay.list.text().head_line(), "the one the cursor is on");
                    }
                    if count > 0 {
                        let shown = overlay.preview.text().buffer().rope().to_string();
                        prop_assert_eq!(shown, ENTRIES[overlay.list.text().head_line().min(count - 1)].1);
                    }
                }
                Call::Fill(entries) => {
                    count = entries;
                    fill(&mut overlay, entries);
                }
                Call::Reopen => {
                    count = 0;
                    overlay.open();
                }
                Call::Draw(cols, rows) => {
                    let area = Area::new(cols, rows);
                    let mut frame = Frame::new(area, None);
                    Canvas::root(&mut frame, &Theme::PLAIN).child(&mut overlay, Rect::new(0, 0, area));
                }
            }
            overlay.check_invariants();
        }
    }
}
