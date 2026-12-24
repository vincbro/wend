//! Drives `ExplorerOverlay` with random keys, directory listings, previews, and draws (S-INVARIANTS).

use proptest::prelude::*;
use wend_term::{canvas::Canvas, frame::Frame, theme::Theme};

use super::*;
use crate::overlay::Overlay;

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Entries(bool),
    Close,
    Draw(u16, u16),
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        2 => Just(KeyCode::Tab),
        2 => Just(KeyCode::Enter),
        2 => Just(KeyCode::Esc),
        5 => prop::sample::select("hjklij/ ".chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
    ];
    prop_oneof![
        6 => code.prop_map(Call::Key),
        2 => any::<bool>().prop_map(Call::Entries),
        1 => Just(Call::Close),
        2 => (0..150u16, 0..30u16).prop_map(|(cols, rows)| Call::Draw(cols, rows)),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_explorer_invariants(
        calls in prop::collection::vec(call(), 0..30),
    ) {
        let config = Config::default();
        let mut overlay = ExplorerOverlay::new(&config).unwrap();
        let mut outputs = Vec::new();
        let mut requests = Vec::new();
        overlay.open_files(PathBuf::from("/repo"), &mut outputs);

        for call in calls {
            match call {
                Call::Key(code) => {
                    drop(overlay.key_press(Key::new(code), &mut requests));
                    while overlay.take_output().is_some() {}
                }
                Call::Entries(nested) => {
                    let path = if nested { Path::new("/repo/src") } else { Path::new("/repo") };
                    let entries = [
                        DirEntry { name: "src".into(), is_dir: !nested },
                        DirEntry { name: "main.rs".into(), is_dir: false },
                    ];
                    overlay.take_dir_entries(path, entries.into(), &mut outputs);
                }
                Call::Close => {
                    drop(overlay.close());
                }
                Call::Draw(cols, rows) => {
                    let area = Area::new(cols, rows);
                    let mut frame = Frame::new(area, None);
                    let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                    overlay.render(Rect::new(0, 0, area), &mut canvas);
                }
            }
            overlay.check_invariants();
        }
    }
}
