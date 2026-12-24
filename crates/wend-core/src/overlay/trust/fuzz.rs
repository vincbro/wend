use std::path::Path;

use proptest::prelude::*;
use wend_term::{
    canvas::Canvas,
    frame::{Area, Frame},
    theme::Theme,
};

use super::*;
use crate::{input::key::KeyCode, overlay::Overlay};

const FOLDERS: [&str; 3] = ["/p", "/a/very/long/folder/漢字/e\u{301}", "/line\nbreak"];

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Reopen(usize),
    Draw(u16, u16),
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        3 => Just(KeyCode::Enter),
        3 => Just(KeyCode::Char('j')),
        2 => Just(KeyCode::Char('k')),
        1 => Just(KeyCode::Esc),
        3 => prop::sample::select("ioOdGghlvx/:nNp ".chars().collect::<Vec<_>>())
            .prop_map(KeyCode::Char),
    ];
    prop_oneof![
        8 => code.prop_map(Call::Key),
        1 => (0..FOLDERS.len()).prop_map(Call::Reopen),
        2 => (0..90_u16, 0..8_u16).prop_map(|(cols, rows)| Call::Draw(cols, rows)),
    ]
}

proptest! {
    #[test]
    fn only_a_pick_on_the_second_line_of_the_folder_asked_about_trusts(
        calls in prop::collection::vec(call(), 0..40),
    ) {
        let mut overlay = TrustOverlay::new(&Config::default()).unwrap();
        overlay.open(Path::new(FOLDERS[0]));
        let mut folder = FOLDERS[0];
        // Whether any key but Enter was pressed since the folder was asked about
        let mut moved = false;
        let mut requests = vec![];

        for call in calls {
            match call {
                Call::Key(code) => {
                    moved |= code != KeyCode::Enter;
                    overlay.key_press(Key::new(code), &mut requests).unwrap();
                    let line = overlay.body.head_line();
                    if let Some(Output::Trust { folder: about, trusted }) = overlay.take_output() {
                        prop_assert_eq!(&*about, Path::new(folder));
                        prop_assert_eq!(trusted, line == 1);
                        prop_assert!(moved || !trusted, "Enter alone never trusts");
                    }
                }
                Call::Reopen(at) => {
                    folder = FOLDERS[at];
                    moved = false;
                    overlay.open(Path::new(folder));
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
