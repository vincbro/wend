//! Drives `HarnessSurface` with random keys, inputs, flow choices, ticks, and resizes,
//! checking its invariants after every call (S-INVARIANTS).

use std::{path::Path, time::Duration};

use proptest::prelude::*;
use wend_harness::{Event as HarnessEvent, Orchestra, OrchestraFlow, RunId, Task};
use wend_term::{canvas::Canvas, frame::Frame, theme::Theme};

use super::*;

#[derive(Debug, Clone)]
enum Call {
    Key(KeyCode),
    Text(String),
    Activity(usize, usize),
    Error(String),
    Flow(OrchestraFlow),
    NewSession,
    Cancel,
    Tick(u64),
    Resize(u16, u16),
    Draw,
}

fn call() -> impl Strategy<Value = Call> {
    let code = prop_oneof![
        2 => Just(KeyCode::Tab),
        2 => Just(KeyCode::Enter),
        2 => Just(KeyCode::Esc),
        2 => Just(KeyCode::Backspace),
        4 => prop::sample::select("ijka/x ".chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
    ];
    prop_oneof![
        6 => code.prop_map(Call::Key),
        2 => prop_oneof![Just("hello".to_owned()), Just("— ünï 🙂\n".to_owned())].prop_map(Call::Text),
        1 => (0..3usize, 0..3usize).prop_map(|(runs, subagents)| Call::Activity(runs, subagents)),
        1 => Just(Call::Error("failed".to_owned())),
        1 => prop_oneof![Just(OrchestraFlow::Ask), Just(OrchestraFlow::Ideas), Just(OrchestraFlow::StartWork)].prop_map(Call::Flow),
        1 => Just(Call::NewSession),
        1 => Just(Call::Cancel),
        1 => (0..500u64).prop_map(Call::Tick),
        1 => (0..140u16, 0..40u16).prop_map(|(cols, rows)| Call::Resize(cols, rows)),
        2 => Just(Call::Draw),
    ]
}

fn sample_run_id() -> RunId {
    let mut orchestra = Orchestra::new();
    let mut effects = Vec::new();
    orchestra.submit("agy", Task::new("p", Path::new(".")), &mut effects)
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_harness_invariants(
        calls in prop::collection::vec(call(), 0..30),
    ) {
        let config = Config::default();
        let mut harness = HarnessSurface::new(Rect::new(0, 0, Area::new(100, 24)), &config).unwrap();
        let run = sample_run_id();
        let mut requests = Vec::new();
        let mut outputs = Vec::new();
        let mut elapsed = 0u64;

        for call in calls {
            match call {
                Call::Key(code) => harness.key_press(Key::new(code), &mut requests, &mut outputs),
                Call::Text(chunk) => harness.apply_input(HarnessInput::Event {
                    run,
                    is_orchestra: true,
                    event: HarnessEvent::Text(chunk.into()),
                }),
                Call::Activity(active_runs, active_subagents) => {
                    harness.apply_input(HarnessInput::Activity {
                        active_runs,
                        active_subagents,
                    });
                }
                Call::Error(message) => harness.apply_input(HarnessInput::Error(message.into())),
                Call::Flow(flow) => harness.apply_flow_choice(FlowChoice::SetFlow(flow), &mut outputs),
                Call::NewSession => harness.apply_flow_choice(FlowChoice::NewSession, &mut outputs),
                Call::Cancel => harness.cancel_pending(),
                Call::Tick(delta) => {
                    elapsed = elapsed.saturating_add(delta);
                    harness.tick(Duration::from_millis(elapsed));
                }
                Call::Resize(cols, rows) => harness.resize(Rect::new(0, 0, Area::new(cols, rows))),
                Call::Draw => {
                    let area = harness.area.area;
                    let mut frame = Frame::new(area, None);
                    let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
                    harness.render(&mut canvas);
                }
            }
            harness.check_invariants();
        }
    }
}
