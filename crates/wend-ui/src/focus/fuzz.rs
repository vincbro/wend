//! Drives a focus with random orders, focuses, blurs and steps, and checks it against a plain
//! model of who has the keys.

use proptest::{collection, prelude::*};

use super::*;

#[derive(Debug, Clone)]
enum Call {
    SetOrder(Vec<u32>),
    Focus(u32),
    Blur,
    Next,
    Previous,
}

/// Few numbers, so an order repeats a box and a focus misses one often.
fn number() -> impl Strategy<Value = u32> {
    0..6u32
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        collection::vec(number(), 0..8).prop_map(Call::SetOrder),
        number().prop_map(Call::Focus),
        Just(Call::Blur),
        Just(Call::Next),
        Just(Call::Previous),
    ]
}

proptest! {
    /// Whoever has the focus is in the order, Tab goes round it both ways, and a focus that
    /// can't be given changes nothing, whatever order things are done in.
    #[test]
    fn a_focus_gives_the_keys_where_the_model_does_after_any_calls(
        calls in collection::vec(call(), 0..80),
    ) {
        let mut focus = Focus::new();
        let mut order: Vec<u32> = Vec::new();
        let mut current: Option<u32> = None;
        for call in calls {
            match call {
                Call::SetOrder(numbers) => {
                    let ids: Vec<Id> = numbers.iter().copied().map(Id::new).collect();
                    focus.set_order(&ids);
                    order.clear();
                    for number in numbers {
                        if !order.contains(&number) {
                            order.push(number);
                        }
                    }
                    current = current.filter(|number| order.contains(number));
                }
                Call::Focus(number) => {
                    let took = focus.focus(Id::new(number));
                    prop_assert_eq!(took, order.contains(&number));
                    if took {
                        current = Some(number);
                    }
                }
                Call::Blur => {
                    focus.blur();
                    current = None;
                }
                Call::Next | Call::Previous => {
                    let is_next = matches!(call, Call::Next);
                    let got = if is_next { focus.focus_next() } else { focus.focus_previous() };
                    let place = current.and_then(|number| order.iter().position(|&other| other == number));
                    current = match (order.len(), place, is_next) {
                        (0, ..) => None,
                        (_, None, true) => order.first().copied(),
                        (_, None, false) => order.last().copied(),
                        (len, Some(place), true) => order.get((place + 1) % len).copied(),
                        (len, Some(place), false) => order.get((place + len - 1) % len).copied(),
                    };
                    prop_assert_eq!(got.map(Id::number), current);
                }
            }

            focus.check_invariants();
            let held: Vec<u32> = focus.order().iter().map(|id| id.number()).collect();
            prop_assert_eq!(held, order.clone());
            prop_assert_eq!(focus.current().map(Id::number), current);
        }
    }
}
