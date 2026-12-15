//! Drives an animator with random sets, motions and steps, and checks it against a plain model of
//! what it holds.

use std::time::Duration;

use proptest::{collection, prelude::*};

use super::*;

/// What a caller can do to an animator.
#[derive(Debug, Clone)]
enum Call {
    Set {
        id: u32,
        units: i32,
    },
    Animate {
        at: u64,
        id: u32,
        units: i32,
        length: u64,
        easing: Easing,
    },
    Step {
        at: u64,
    },
}

fn easing() -> impl Strategy<Value = Easing> {
    prop_oneof![
        Just(Easing::Linear),
        Just(Easing::EaseIn),
        Just(Easing::EaseOut),
        Just(Easing::EaseInOut)
    ]
}

/// Times are in a short range so that motions meet and end, and they go back as well as on.
fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        (0..4u32, -60..60i32).prop_map(|(id, units)| Call::Set { id, units }),
        (0..2000u64, 0..4u32, -60..60i32, 0..600u64, easing()).prop_map(
            |(at, id, units, length, easing)| Call::Animate {
                at,
                id,
                units,
                length,
                easing
            }
        ),
        (0..2500u64).prop_map(|at| Call::Step { at }),
    ]
}

/// What the animator holds, done the plain way: a value and the motion it is in.
#[derive(Debug, Default)]
struct Model {
    now: Duration,
    slots: Vec<(Id, Fixed, Option<Tween>)>,
}

impl Model {
    fn slot(&mut self, id: Id) -> Option<&mut (Id, Fixed, Option<Tween>)> {
        self.slots.iter_mut().find(|slot| slot.0 == id)
    }

    fn set(&mut self, id: Id, value: Fixed) {
        match self.slot(id) {
            Some(slot) => *slot = (id, value, None),
            None => self.slots.push((id, value, None)),
        }
    }

    fn animate(&mut self, at: Duration, id: Id, to: Fixed, length: Duration, easing: Easing) {
        self.now = self.now.max(at);
        let now = self.now;
        match self.slot(id) {
            Some(slot) => {
                let from = slot.2.map_or(slot.1, |motion| motion.value(now));
                slot.2 = Some(Tween::new(from, to, now, length, easing));
            }
            None => self.set(id, to),
        }
    }

    fn step(&mut self, at: Duration) {
        self.now = self.now.max(at);
        let now = self.now;
        for slot in &mut self.slots {
            if let Some(motion) = slot.2 {
                slot.1 = motion.value(now);
            }
            slot.2 = slot.2.filter(|motion| !motion.is_finished(now));
        }
    }

    fn is_moving(&self) -> bool {
        self.slots.iter().any(|slot| slot.2.is_some())
    }
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

proptest! {
    /// Whatever is done to it, an animator shows what the model does after every call, asks for
    /// no wake while nothing moves and for one after the step while something does, and keeps its
    /// own invariants, which every call checks.
    #[test]
    fn an_animator_shows_what_the_model_does_after_any_calls(
        calls in collection::vec(call(), 0..60),
    ) {
        let mut animator = Animator::new();
        let mut model = Model::default();
        for call in calls {
            let mut wake = None;
            let mut stepped = false;
            match call {
                Call::Set { id, units } => {
                    animator.set(Id::new(id), Fixed::from_units(units));
                    model.set(Id::new(id), Fixed::from_units(units));
                }
                Call::Animate { at, id, units, length, easing } => {
                    let to = Fixed::from_units(units);
                    animator.animate(ms(at), Id::new(id), to, ms(length), easing);
                    model.animate(ms(at), Id::new(id), to, ms(length), easing);
                }
                Call::Step { at } => {
                    wake = animator.step(ms(at), Fixed::ONE);
                    model.step(ms(at));
                    stepped = true;
                }
            }

            prop_assert_eq!(animator.now(), model.now);
            for (id, value, _) in &model.slots {
                prop_assert_eq!(animator.value(*id), *value, "the value of {:?}", id);
            }
            prop_assert_eq!(animator.is_moving(), model.is_moving());
            if stepped {
                prop_assert_eq!(wake.is_some(), model.is_moving(), "a wake exactly while it moves");
                if let Some(wake) = wake {
                    prop_assert!(wake >= model.now + MIN_GAP, "a wake is no sooner than the gap");
                }
            }
        }
    }
}
