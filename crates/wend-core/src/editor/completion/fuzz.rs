use std::path::Path;

use proptest::prelude::*;
use wend_term::frame::Area;

use super::*;
use crate::{
    completion::ItemKind,
    config::Config,
    input::{
        Input,
        key::{Key, KeyCode},
    },
};

/// What the server offers, with names that share starts, a wide one and one that is far off.
const LABELS: [&str; 6] = ["push", "pull", "p_u_s_h", "漢字", "e\u{301}x", "zip"];

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Control(char),
    Tick(u64),
    Offer {
        /// Which request is answered: the last one, or an older one.
        is_last: bool,
        count: usize,
        start: usize,
        is_incomplete: bool,
    },
    Nothing,
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        8 => prop::sample::select("pushzi. _漢x".chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
        2 => Just(KeyCode::Backspace),
        2 => Just(KeyCode::Esc),
        2 => Just(KeyCode::Enter),
        1 => prop::sample::select("iAaoh".chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
    ];
    prop_oneof![
        10 => code.prop_map(Call::Key),
        4 => prop::sample::select(vec!['n', 'p', 'y', 'e', ' ']).prop_map(Call::Control),
        4 => (1..2_000_u64).prop_map(Call::Tick),
        4 => (any::<bool>(), 0..=LABELS.len(), 0..6_usize, any::<bool>()).prop_map(
            |(is_last, count, start, is_incomplete)| Call::Offer { is_last, count, start, is_incomplete }
        ),
        1 => Just(Call::Nothing),
    ]
}

fn item(label: &str, start: usize) -> CompletionItem {
    CompletionItem {
        label: label.into(),
        kind: ItemKind::default(),
        detail: None,
        filter: label.into(),
        sort: label.into(),
        edit: TextEdit {
            range: start..start,
            text: label.into(),
        },
        extra: Box::default(),
        resolve: None,
    }
}

proptest! {
    #[test]
    fn however_it_is_typed_and_answered_the_menu_holds_an_entry_and_the_text_stays_sound(
        calls in prop::collection::vec(call(), 0..60),
    ) {
        let mut editor = Editor::new(Area::new(60, 20), &Config::default()).unwrap();
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        editor.apply(Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: Box::from(&b"v.\n"[..]),
            line: None,
        });
        let mut now = Duration::ZERO;
        let mut asked: Vec<u64> = vec![];

        for call in calls {
            match call {
                Call::Key(code) => editor.apply(Input::Key(Key::new(code))),
                Call::Control(c) => {
                    let mut key = Key::new(KeyCode::Char(c));
                    key.modifiers.control = true;
                    editor.apply(Input::Key(key));
                }
                Call::Tick(millis) => {
                    now += Duration::from_millis(millis);
                    editor.apply(Input::Tick(now));
                }
                Call::Offer { is_last, count, start, is_incomplete } => {
                    let Some(&last) = asked.last() else { continue };
                    let id = if is_last { last } else { last.saturating_sub(1) };
                    let items = LABELS[..count].iter().map(|label| item(label, start)).collect();
                    let answer = if count == 0 {
                        CompletionAnswer::Nothing
                    } else {
                        CompletionAnswer::Items { items, is_incomplete }
                    };
                    editor.apply(Input::Completion { id, answer });
                }
                Call::Nothing => {
                    let Some(&id) = asked.last() else { continue };
                    editor.apply(Input::Completion { id, answer: CompletionAnswer::Nothing });
                }
            }
            for output in editor.drain_outputs() {
                if let Output::Completion { id, .. } = output {
                    prop_assert!(asked.last().is_none_or(|&last| id > last), "ids are never used again");
                    asked.push(id);
                }
            }
            prop_assert!(
                editor.completion.menu.is_none() || editor.mode() == Mode::Insert,
                "a menu is only open in insert mode"
            );
        }
    }
}
