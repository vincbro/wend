//! Drives the orchestra with random submits and events, some of runs that don't exist, and
//! checks it against a plain model: how many runs there are, and that a run that has ended stays
//! as it ended.

use std::path::Path;

use proptest::{collection, prelude::*};

use super::*;
use crate::{Status, SubagentState, Usage};

#[derive(Debug, Clone)]
enum Call {
    Submit,
    Event(usize, Event),
    Reopen(usize),
}

fn text() -> impl Strategy<Value = Box<str>> {
    prop_oneof![Just("".into()), Just("a".into()), Just("ünï 🙂".into())]
}

fn event() -> impl Strategy<Value = Event> {
    let id = || prop_oneof![Just(Box::<str>::from("t1")), Just("t2".into())];
    let subagent_state = prop_oneof![
        Just(SubagentState::Running),
        Just(SubagentState::Idle),
        Just(SubagentState::NeedsInput),
    ];
    prop_oneof![
        text().prop_map(|session| Event::Started { session }),
        text().prop_map(Event::Text),
        text().prop_map(Event::Thinking),
        (id(), text()).prop_map(|(id, name)| Event::Tool {
            id,
            name,
            input: "{}".into()
        }),
        (id(), text(), any::<bool>()).prop_map(|(id, output, is_error)| Event::ToolResult {
            id,
            output,
            is_error
        }),
        (id(), subagent_state).prop_map(|(id, state)| Event::Subagent {
            id,
            title: None,
            state,
        }),
        any::<(u64, u64)>().prop_map(|(input_tokens, output_tokens)| Event::Usage(Usage {
            input_tokens,
            output_tokens,
            cost_micros: None,
            context_size: None,
        })),
        text().prop_map(|reply| Event::Finished { reply }),
        text().prop_map(Event::Failed),
        (id(), text()).prop_map(|(id, prompt)| {
            Event::NeedsInput(InputRequest {
                id,
                prompt,
                kind: InputKind::Edit,
                options: [InputOption {
                    id: "allow".into(),
                    label: "Allow".into(),
                    kind: OptionKind::AllowOnce,
                }]
                .into(),
            })
        }),
    ]
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        1 => Just(Call::Submit),
        // Runs past the end too
        4 => (0..6usize, event()).prop_map(|(run, event)| Call::Event(run, event)),
        1 => (0..6usize).prop_map(Call::Reopen),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..60)) {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();
        // For each run: how it ended, when it has
        let mut ended: Vec<Option<Status>> = Vec::new();

        for call in calls {
            match call {
                Call::Submit => {
                    let id = orchestra.submit("agy", Task::new("p", Path::new(".")), &mut effects);
                    prop_assert_eq!(effects.len(), 1, "one start for one submit");
                    prop_assert_eq!(id.index(), ended.len());
                    ended.push(None);
                }
                Call::Event(run, event) => {
                    orchestra.event(RunId(run), event, &mut effects);
                    if let Some(run) = orchestra.run(RunId(run)) {
                        let slot = &mut ended[run.id().index()];
                        match (slot.as_ref(), run.is_over()) {
                            (Some(before), true) => prop_assert_eq!(before, run.status(), "an ended run stays as it ended"),
                            (Some(_), false) => prop_assert!(false, "an ended run does not start again"),
                            (None, true) => *slot = Some(run.status().clone()),
                            (None, false) => {}
                        }
                    }
                }
                Call::Reopen(run) => {
                    let reopened = orchestra.reopen(RunId(run));
                    if let Some(slot) = ended.get_mut(run) {
                        if *slot == Some(Status::Finished) {
                            prop_assert!(reopened, "a finished run can be reopened");
                            *slot = None;
                        } else {
                            prop_assert!(!reopened, "only a finished run can be reopened");
                        }
                    } else {
                        prop_assert!(!reopened, "a missing run cannot be reopened");
                    }
                }
            }
        }

        prop_assert_eq!(orchestra.runs().len(), ended.len());
        prop_assert_eq!(orchestra.is_idle(), ended.iter().all(Option::is_some));
    }
}
