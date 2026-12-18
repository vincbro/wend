//! Drives a wait with random calls and checks its invariants after each one, against a plain
//! model: the cover shows exactly when the wait has begun and the delay has gone by the last step.

use proptest::{collection, prelude::*};

use super::*;

#[derive(Debug, Clone)]
enum Call {
    Start(u64),
    Stop,
    Step(u64),
    NextWake(u64),
    Delay(u64),
}

fn call() -> impl Strategy<Value = Call> {
    // Times in milliseconds, with the awkward ones: nothing and past anything that adds up
    let time = || prop_oneof![4 => 0..2_000u64, 1 => Just(0u64), 1 => Just(u64::MAX / 1_000_000)];
    prop_oneof![
        3 => time().prop_map(Call::Start),
        2 => Just(Call::Stop),
        4 => time().prop_map(Call::Step),
        1 => time().prop_map(Call::NextWake),
        1 => prop_oneof![Just(0u64), 1..500u64].prop_map(Call::Delay),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        delay in prop_oneof![Just(0u64), 1..500u64],
        each in prop_oneof![Just(0u64), 1..300u64],
        frames in 1..12u16,
        calls in collection::vec(call(), 0..40),
    ) {
        let mut loading = Loading::new(
            Duration::from_millis(delay),
            Duration::from_millis(each),
            NonZeroU16::new(frames).unwrap(),
        );
        let mut delay = Duration::from_millis(delay);
        let mut began: Option<Duration> = None;
        let mut now = Duration::ZERO;
        for call in calls {
            match call {
                Call::Start(at) => {
                    loading.start(Duration::from_millis(at));
                    began = began.or(Some(Duration::from_millis(at)));
                }
                Call::Stop => {
                    loading.stop();
                    began = None;
                }
                Call::Step(at) => {
                    now = now.max(Duration::from_millis(at));
                    let wake = loading.step(now);
                    if let Some(wake) = wake {
                        prop_assert!(wake > now, "it asks for a time to come");
                    }
                    let should_show = began.is_some_and(|began| now >= began + delay);
                    prop_assert_eq!(loading.frame().is_some(), should_show);
                }
                Call::NextWake(at) => {
                    let asked = Duration::from_millis(at);
                    prop_assert_eq!(loading.next_wake(asked).is_some(), began.is_some());
                }
                Call::Delay(millis) => {
                    delay = Duration::from_millis(millis);
                    loading.set_delay(delay);
                    // What shows is what the last step said, until the next
                }
            }
            prop_assert_eq!(loading.is_waiting(), began.is_some());
            loading.check_invariants();
        }
    }
}
