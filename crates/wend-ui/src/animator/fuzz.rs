//! Drives an animator with random sets, motions, steps and owners, and checks it against a plain
//! model of what it holds and of what is dirty.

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
    Own {
        id: u32,
        owner: u32,
    },
    ClearDirty,
}

fn easing() -> impl Strategy<Value = Easing> {
    prop_oneof![
        Just(Easing::Linear),
        Just(Easing::EaseIn),
        Just(Easing::EaseOut),
        Just(Easing::EaseInOut)
    ]
}

/// How many elements the values can belong to.
const OWNERS: u32 = 3;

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
        (0..4u32, 0..OWNERS).prop_map(|(id, owner)| Call::Own { id, owner }),
        Just(Call::ClearDirty),
    ]
}

/// A value the animator holds, done the plain way.
#[derive(Debug)]
struct Held {
    id: Id,
    value: Fixed,
    motion: Option<Tween>,
    owner: Option<Id>,
    is_dirty: bool,
}

/// What the animator holds, done the plain way.
#[derive(Debug, Default)]
struct Model {
    now: Duration,
    slots: Vec<Held>,
}

impl Model {
    fn slot(&mut self, id: Id) -> Option<&mut Held> {
        self.slots.iter_mut().find(|slot| slot.id == id)
    }

    fn set(&mut self, id: Id, value: Fixed) {
        let Some(slot) = self.slot(id) else {
            self.slots.push(Held {
                id,
                value,
                motion: None,
                owner: None,
                is_dirty: true,
            });
            return;
        };
        slot.is_dirty |= slot.value != value;
        slot.value = value;
        slot.motion = None;
    }

    fn animate(&mut self, at: Duration, id: Id, to: Fixed, length: Duration, easing: Easing) {
        self.now = self.now.max(at);
        let now = self.now;
        let Some(slot) = self.slot(id) else {
            self.set(id, to);
            return;
        };
        let from = slot.motion.map_or(slot.value, |motion| motion.value(now));
        slot.motion = Some(Tween::new(from, to, now, length, easing));
    }

    fn step(&mut self, at: Duration) {
        self.now = self.now.max(at);
        let now = self.now;
        for slot in &mut self.slots {
            let Some(motion) = slot.motion else {
                continue;
            };
            let value = motion.value(now);
            slot.is_dirty |= value.round() != slot.value.round();
            slot.value = value;
            slot.motion = Some(motion).filter(|motion| !motion.is_finished(now));
        }
    }

    fn own(&mut self, id: Id, owner: Id) {
        if self.slot(id).is_none() {
            self.set(id, Fixed::ZERO);
        }
        for slot in self.slots.iter_mut().filter(|slot| slot.id == id) {
            slot.owner = Some(owner);
        }
    }

    fn clear_dirty(&mut self) {
        for slot in &mut self.slots {
            slot.is_dirty = false;
        }
    }

    fn is_dirty(&self, owner: Id) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.owner == Some(owner) && slot.is_dirty)
    }

    fn is_moving(&self) -> bool {
        self.slots.iter().any(|slot| slot.motion.is_some())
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
                Call::Own { id, owner } => {
                    animator.own(Id::new(id), Id::new(owner));
                    model.own(Id::new(id), Id::new(owner));
                }
                Call::ClearDirty => {
                    animator.clear_dirty();
                    model.clear_dirty();
                }
            }

            prop_assert_eq!(animator.now(), model.now);
            for slot in &model.slots {
                prop_assert_eq!(animator.value(slot.id), slot.value, "the value of {:?}", slot.id);
            }
            for owner in (0..OWNERS).map(Id::new) {
                prop_assert_eq!(animator.is_dirty(owner), model.is_dirty(owner), "{:?}", owner);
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
