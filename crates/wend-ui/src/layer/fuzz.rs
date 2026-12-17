//! Drives a stack with random pushes, keys, closes, sweeps and finishes, and checks it against a plain model
//! of the rule for where a key goes.

use proptest::{collection, prelude::*};

use super::*;

#[derive(Debug, Clone)]
enum Call {
    Push {
        takes: u8,
        finishes: u8,
        is_modal: bool,
        closes_on_escape: bool,
        is_on_top: bool,
    },
    Press {
        key: u8,
        is_escape: bool,
    },
    Close {
        index: usize,
    },
    CloseTop,
    CloseAll,
    BeginExits,
    Sweep {
        over: bool,
    },
    FinishClosing,
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        (0..16u8, 0..16u8, any::<[bool; 3]>()).prop_map(
            |(takes, finishes, [is_modal, closes_on_escape, is_on_top])| Call::Push {
                takes,
                finishes,
                is_modal,
                closes_on_escape,
                is_on_top,
            }
        ),
        (0..4u8, any::<bool>()).prop_map(|(key, is_escape)| Call::Press { key, is_escape }),
        (0..8usize).prop_map(|index| Call::Close { index }),
        Just(Call::CloseTop),
        Just(Call::CloseAll),
        Just(Call::BeginExits),
        any::<bool>().prop_map(|over| Call::Sweep { over }),
        Just(Call::FinishClosing),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Open,
    Closing,
    Leaving,
}

#[derive(Debug, Clone, Copy)]
struct ModelLayer {
    takes: u8,
    /// The keys it says it is done at.
    finishes: u8,
    is_modal: bool,
    closes_on_escape: bool,
    is_on_top: bool,
    stage: Stage,
}

/// Where a key goes, as the rule is told: from the top, each open layer in turn.
fn model_press(layers: &mut [ModelLayer], key: u8, is_escape: bool) -> Press {
    for layer in layers
        .iter_mut()
        .rev()
        .filter(|layer| layer.stage == Stage::Open)
    {
        if layer.finishes >> key & 1 == 1 {
            layer.stage = Stage::Closing;
            return Press::Closed;
        }
        if layer.takes >> key & 1 == 1 {
            return Press::Consumed;
        }
        if is_escape && layer.closes_on_escape {
            layer.stage = Stage::Closing;
            return Press::Closed;
        }
        if layer.is_modal {
            break;
        }
    }
    Press::Ignored
}

proptest! {
    /// A key goes where the rule says, a closed layer is never given one, an exit begins once and
    /// a layer is swept only after it began, finishing hands over exactly what was closing, whatever order things are done in.
    #[test]
    fn a_stack_sends_keys_where_the_model_does_after_any_calls(
        calls in collection::vec(call(), 0..80),
    ) {
        let mut stack: Stack<(u8, u8)> = Stack::new();
        let mut model: Vec<ModelLayer> = Vec::new();
        for call in calls {
            match call {
                Call::Push { takes, finishes, is_modal, closes_on_escape, is_on_top } => {
                    let mut layer = Layer::new((takes, finishes));
                    if is_modal {
                        layer = layer.modal();
                    }
                    if closes_on_escape {
                        layer = layer.closing_on_escape();
                    }
                    if is_on_top {
                        layer = layer.on_top();
                    }
                    stack.push(layer);
                    let at = if is_on_top {
                        model.len()
                    } else {
                        model.iter().filter(|layer| !layer.is_on_top).count()
                    };
                    let stage = Stage::Open;
                    model.insert(at, ModelLayer { takes, finishes, is_modal, closes_on_escape, is_on_top, stage });
                }
                Call::Press { key, is_escape } => {
                    let mut given = Vec::new();
                    let got = stack.press(key, is_escape, |content, key| {
                        given.push(*content);
                        let (takes, finishes) = *content;
                        if finishes >> key & 1 == 1 {
                            Handled::Close
                        } else if takes >> key & 1 == 1 {
                            Handled::Consumed
                        } else {
                            Handled::Ignored
                        }
                    });
                    let open: Vec<(u8, u8)> = model
                        .iter()
                        .filter(|layer| layer.stage == Stage::Open)
                        .map(|layer| (layer.takes, layer.finishes))
                        .collect();
                    prop_assert_eq!(got, model_press(&mut model, key, is_escape));
                    prop_assert!(
                        given.iter().all(|content| open.contains(content)),
                        "a layer that is closing was given a key"
                    );
                }
                Call::Close { index } => {
                    stack.close(index);
                    if let Some(layer) = model.get_mut(index)
                        && layer.stage == Stage::Open
                    {
                        layer.stage = Stage::Closing;
                    }
                }
                Call::CloseTop => {
                    stack.close_top();
                    if let Some(layer) =
                        model.iter_mut().rfind(|layer| layer.stage == Stage::Open && !layer.is_on_top)
                    {
                        layer.stage = Stage::Closing;
                    }
                }
                Call::CloseAll => {
                    stack.close_all();
                    for layer in model.iter_mut().filter(|layer| layer.stage == Stage::Open && !layer.is_on_top) {
                        layer.stage = Stage::Closing;
                    }
                }
                Call::BeginExits => {
                    let mut begun = 0;
                    stack.begin_exits(|_| begun += 1);
                    let mut expected = 0;
                    for layer in model.iter_mut().filter(|layer| layer.stage == Stage::Closing) {
                        layer.stage = Stage::Leaving;
                        expected += 1;
                    }
                    prop_assert_eq!(begun, expected, "an exit begins once");
                }
                Call::Sweep { over } => {
                    let swept = stack.sweep(|_| over);
                    let before = model.len();
                    model.retain(|layer| !(over && layer.stage == Stage::Leaving));
                    prop_assert_eq!(swept, before - model.len());
                }
                Call::FinishClosing => {
                    let mut handed = Vec::new();
                    stack.finish_closing(|content| handed.push(content));
                    let expected: Vec<(u8, u8)> = model
                        .iter()
                        .rev()
                        .filter(|layer| layer.stage != Stage::Open)
                        .map(|layer| (layer.takes, layer.finishes))
                        .collect();
                    model.retain(|layer| layer.stage == Stage::Open);
                    prop_assert_eq!(handed, expected, "every closing layer, from the top down");
                }
            }

            prop_assert_eq!(stack.len(), model.len());
            let top = model.iter().rfind(|layer| layer.stage == Stage::Open && !layer.is_on_top);
            prop_assert_eq!(
                stack.top().map(|layer| *layer.content()),
                top.map(|layer| (layer.takes, layer.finishes))
            );
            for (layer, expected) in stack.layers().iter().zip(&model) {
                prop_assert_eq!(*layer.content(), (expected.takes, expected.finishes));
                prop_assert_eq!(layer.is_closing(), expected.stage != Stage::Open);
                prop_assert_eq!(layer.is_modal(), expected.is_modal);
                prop_assert_eq!(layer.closes_on_escape(), expected.closes_on_escape);
                prop_assert_eq!(layer.is_on_top(), expected.is_on_top);
            }
        }
    }
}
