//! Drives the search box with random calls and checks its invariants after each one
//! (S-INVARIANTS), against a plain string for what the query says.

use proptest::{collection, prelude::*};
use wend_text::Mode;

use super::{Event, SearchBox};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, FindAction, OverlayAction, OverlayKind},
        key::{Key, KeyCode},
    },
};

#[derive(Debug, Clone)]
enum Call {
    Type(char),
    Backspace,
    Clear,
    Mode(Mode),
}

fn call() -> impl Strategy<Value = Call> {
    let character = prop::sample::select("aZ /_é漢\u{301}".chars().collect::<Vec<_>>());
    let mode = prop_oneof![Just(Mode::Normal), Just(Mode::Select), Just(Mode::Insert)];
    prop_oneof![
        6 => character.prop_map(Call::Type),
        2 => Just(Call::Backspace),
        1 => Just(Call::Clear),
        1 => mode.prop_map(Call::Mode),
    ]
}

proptest! {
    #[test]
    fn the_query_is_what_was_typed(calls in collection::vec(call(), 0..40)) {
        let find = |action| Action::Overlay(OverlayAction::Find(action));
        let mut search = SearchBox::new(
            &Config::default(),
            Target::Overlay(OverlayKind::Find),
            "/ ",
            find(FindAction::Confirm),
            Some(find(FindAction::Close)),
        )
        .unwrap();
        search.set_mode(Mode::Insert);
        let mut typed = String::new();
        let mut requests = vec![];
        for call in calls {
            let before = search.query().to_owned();
            match call {
                Call::Type(character) => {
                    search.set_mode(Mode::Insert);
                    let pressed = search.key_press(Key::new(KeyCode::Char(character)), &mut requests);
                    typed.push(character);
                    prop_assert_eq!(pressed.event, Some(Event::Changed), "a character was typed");
                }
                Call::Backspace => {
                    search.set_mode(Mode::Insert);
                    let pressed = search.key_press(Key::new(KeyCode::Backspace), &mut requests);
                    prop_assert_eq!(pressed.event.is_some(), before != search.query());
                    prop_assert!(typed.starts_with(search.query()), "only the end is removed");
                    search.query().clone_into(&mut typed);
                }
                Call::Clear => {
                    search.clear();
                    typed.clear();
                }
                Call::Mode(mode) => search.set_mode(mode),
            }
            search.check_invariants();
            prop_assert_eq!(search.query(), typed.as_str());
        }
    }
}
