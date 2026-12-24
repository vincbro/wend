//! Drives `TasksOverlay` with random task lists, keys, previews, and draws (S-INVARIANTS).

use proptest::prelude::*;
use wend_term::{canvas::Canvas, frame::Frame, theme::Theme};

use super::*;
use crate::overlay::Overlay;

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Refresh(bool),
    Preview(String),
    Close,
    Draw(u16, u16),
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        2 => Just(KeyCode::Tab),
        2 => Just(KeyCode::Enter),
        2 => Just(KeyCode::Esc),
        5 => prop::sample::select("jki/ ".chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
    ];
    prop_oneof![
        6 => code.prop_map(Call::Key),
        2 => any::<bool>().prop_map(Call::Refresh),
        1 => Just(Call::Preview("# Task\n— details".to_owned())),
        1 => Just(Call::Close),
        2 => (0..150u16, 0..30u16).prop_map(|(cols, rows)| Call::Draw(cols, rows)),
    ]
}

fn sample_tasks(with_cycle: bool) -> Vec<TaskRecord> {
    vec![
        TaskRecord {
            id: "t1".into(),
            title: "First".into(),
            status: TaskStatus::Ready,
            depends_on: if with_cycle {
                ["t2".into()].into()
            } else {
                Box::default()
            },
            owned_modules: Box::default(),
            hand_written: false,
            branch: None,
            runner: None,
            model: None,
            bound_worktree: None,
        },
        TaskRecord {
            id: "t2".into(),
            title: "Second".into(),
            status: TaskStatus::Approved,
            depends_on: ["t1".into()].into(),
            owned_modules: Box::default(),
            hand_written: false,
            branch: None,
            runner: None,
            model: None,
            bound_worktree: None,
        },
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_tasks_overlay_invariants(
        calls in prop::collection::vec(call(), 0..30),
    ) {
        let config = Config::default();
        let mut overlay = TasksOverlay::new(&config).unwrap();
        overlay.open(&sample_tasks(false), ProgressStats::default());
        let mut requests = Vec::new();

        for call in calls {
            match call {
                Call::Key(code) => {
                    drop(overlay.key_press(Key::new(code), &mut requests));
                    drop(overlay.take_output());
                }
                Call::Refresh(with_cycle) => {
                    overlay.refresh(&sample_tasks(with_cycle), ProgressStats::default());
                }
                Call::Preview(md) => {
                    let _ = overlay.show_preview("t1", &md);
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
