//! Drives an animator with random sets, motions with and without a delay, spins, stops, removals,
//! steps and owners, and checks it against a plain model of what it holds and of what is dirty.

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
        delay: u64,
        id: u32,
        units: i32,
        length: u64,
        easing: Easing,
    },
    Spin {
        at: u64,
        id: u32,
        frames: u16,
        each: u64,
    },
    Stop {
        id: u32,
    },
    Remove {
        id: u32,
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
        (
            0..2000u64,
            prop_oneof![Just(0), 1..500u64],
            0..4u32,
            -60..60i32,
            0..600u64,
            easing()
        )
            .prop_map(|(at, delay, id, units, length, easing)| Call::Animate {
                at,
                delay,
                id,
                units,
                length,
                easing
            }),
        (0..2500u64, 0..4u32, 1..12u16, 1..400u64).prop_map(|(at, id, frames, each)| {
            Call::Spin {
                at,
                id,
                frames,
                each,
            }
        }),
        (0..4u32).prop_map(|id| Call::Stop { id }),
        (0..4u32).prop_map(|id| Call::Remove { id }),
        (0..2500u64).prop_map(|at| Call::Step { at }),
        (0..4u32, 0..OWNERS).prop_map(|(id, owner)| Call::Own { id, owner }),
        Just(Call::ClearDirty),
    ]
}

/// What a value is in the middle of. A spin is its frames and the milliseconds of each.
#[derive(Debug, Clone, Copy)]
enum Moving {
    Tween(Tween),
    Spin { frames: u16, each: u64 },
}

impl Moving {
    fn value(self, now: Duration) -> Fixed {
        match self {
            Self::Tween(tween) => tween.value(now),
            Self::Spin { frames, each } => {
                let millis = u64::try_from(now.as_millis()).unwrap();
                let frame = millis / each % u64::from(frames);
                Fixed::from_units(i32::try_from(frame).unwrap())
            }
        }
    }
}

/// A value the animator holds, done the plain way.
#[derive(Debug)]
struct Held {
    id: Id,
    value: Fixed,
    motion: Option<Moving>,
    owner: Option<Id>,
    is_dirty: bool,
}

/// What the animator holds, done the plain way.
#[derive(Debug, Default)]
struct Model {
    now: Duration,
    slots: Vec<Held>,
    /// The owners of what was removed since the dirt was cleared.
    bereft: Vec<Id>,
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

    fn animate(
        &mut self,
        at: Duration,
        delay: Duration,
        id: Id,
        to: Fixed,
        length: Duration,
        easing: Easing,
    ) {
        self.now = self.now.max(at);
        let now = self.now;
        let Some(slot) = self.slot(id) else {
            self.set(id, to);
            return;
        };
        let from = slot.motion.map_or(slot.value, |motion| motion.value(now));
        slot.motion = Some(Moving::Tween(Tween::new(
            from,
            to,
            now + delay,
            length,
            easing,
        )));
    }

    fn spin(&mut self, at: Duration, id: Id, frames: u16, each: u64) {
        self.now = self.now.max(at);
        let spin = Moving::Spin { frames, each };
        self.set(id, spin.value(self.now));
        if let Some(slot) = self.slot(id) {
            slot.motion = Some(spin);
        }
    }

    fn stop(&mut self, id: Id) {
        if let Some(slot) = self.slot(id) {
            slot.motion = None;
        }
    }

    fn remove(&mut self, id: Id) {
        if let Some(owner) = self.slot(id).and_then(|slot| slot.owner) {
            self.bereft.push(owner);
        }
        self.slots.retain(|slot| slot.id != id);
    }

    fn step(&mut self, at: Duration) {
        self.now = self.now.max(at);
        let now = self.now;
        for slot in &mut self.slots {
            let Some(motion) = slot.motion else {
                continue;
            };
            let value = motion.value(now);
            // At a step of one unit, a frame number that changed is another step too
            slot.is_dirty |= value.round() != slot.value.round();
            slot.value = value;
            slot.motion = Some(motion).filter(|motion| match motion {
                Moving::Tween(tween) => !tween.is_finished(now),
                Moving::Spin { .. } => true,
            });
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
        self.bereft.clear();
    }

    fn is_dirty(&self, owner: Id) -> bool {
        self.bereft.contains(&owner)
            || self
                .slots
                .iter()
                .any(|slot| slot.owner == Some(owner) && slot.is_dirty)
    }

    fn is_moving(&self) -> bool {
        self.slots.iter().any(|slot| slot.motion.is_some())
    }

    /// Whether anything will show as something else later, which a spin of one frame won't.
    fn wants_wake(&self) -> bool {
        self.slots.iter().any(|slot| match slot.motion {
            Some(Moving::Tween(_)) => true,
            Some(Moving::Spin { frames, .. }) => frames > 1,
            None => false,
        })
    }
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

proptest! {
    /// Whatever is done to it, an animator shows what the model does after every call, asks for
    /// no wake while nothing changes by itself and for one after the step while something does,
    /// and keeps its own invariants, which every call checks.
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
                Call::Animate { at, delay, id, units, length, easing } => {
                    let to = Fixed::from_units(units);
                    animator.animate_after(ms(at), ms(delay), Id::new(id), to, ms(length), easing);
                    model.animate(ms(at), ms(delay), Id::new(id), to, ms(length), easing);
                }
                Call::Remove { id } => {
                    animator.remove(Id::new(id));
                    model.remove(Id::new(id));
                }
                Call::Spin { at, id, frames, each } => {
                    animator.spin(ms(at), Id::new(id), NonZeroU16::new(frames).unwrap(), ms(each));
                    model.spin(ms(at), Id::new(id), frames, each);
                }
                Call::Stop { id } => {
                    animator.stop(Id::new(id));
                    model.stop(Id::new(id));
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
            for id in (0..4).map(Id::new) {
                let value = model.slot(id).map_or(Fixed::ZERO, |slot| slot.value);
                prop_assert_eq!(animator.value(id), value, "the value of {:?}", id);
            }
            for owner in (0..OWNERS).map(Id::new) {
                prop_assert_eq!(animator.is_dirty(owner), model.is_dirty(owner), "{:?}", owner);
            }
            prop_assert_eq!(animator.is_moving(), model.is_moving());
            if model.wants_wake() {
                prop_assert!(animator.next_wake().is_some(), "what will change is asked for");
            }
            if !model.is_moving() {
                prop_assert_eq!(animator.next_wake(), None);
            }
            if stepped {
                prop_assert_eq!(animator.next_wake(), wake, "a step returns the next wake");
                prop_assert_eq!(wake.is_some(), model.wants_wake(), "a wake exactly while something will change");
                if let Some(wake) = wake {
                    prop_assert!(wake >= model.now + MIN_GAP, "a wake is no sooner than the gap");
                }
            }
        }
    }
}
