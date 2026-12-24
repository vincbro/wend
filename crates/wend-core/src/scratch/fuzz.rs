//! Drives a scratch with random calls and checks its invariants after each one (S-INVARIANTS).

use std::num::NonZeroUsize;

use proptest::{collection, prelude::*};
use wend_term::{frame::Rect, testing};
use wend_text::buffer::Buffer;

use super::Scratch;
use crate::{
    config::Config, input::action::TextBoxAction, syntax::Highlighter,
    text_box::fuzz::text_box_action,
};

/// One public call on a scratch, with its arguments.
#[derive(Debug, Clone)]
enum Call {
    Perform(TextBoxAction),
    Resize(Rect),
    CursorPosition,
    Update(String),
    OpenBuffer(String),
    /// Sets a config whose line numbers have at least this many digits.
    SetMinDigits(usize),
    SetLayout {
        max_width: Option<u16>,
        tab_width: Option<usize>,
    },
}

impl Call {
    fn run(self, scratch: &mut Scratch) {
        match self {
            Self::Perform(action) => scratch.perform(action),
            Self::Resize(rect) => scratch.resize(rect),
            Self::CursorPosition => {
                scratch.cursor_position();
            }
            Self::Update(text) => scratch.update(text.as_bytes()).unwrap(),
            Self::OpenBuffer(text) => {
                scratch.open_buffer(Buffer::from(text.as_str()), Highlighter::new());
            }
            Self::SetMinDigits(min_digits) => {
                let mut config = Config::default();
                config.line_numbers.min_digits = min_digits;
                scratch.set_config(&config).unwrap();
            }
            Self::SetLayout {
                max_width,
                tab_width,
            } => {
                scratch.set_layout(max_width, tab_width.and_then(NonZeroUsize::new));
            }
        }
    }
}

fn call() -> impl Strategy<Value = Call> {
    let min_digits =
        prop_oneof![3 => 0..=6usize, 1 => prop::sample::select(vec![70_000, usize::MAX])];
    let max_width = prop::option::of(prop_oneof![1..=120u16, Just(0), Just(u16::MAX)]);
    let tab_width = prop::option::of(
        prop_oneof![3 => 1..=8usize, 1 => prop::sample::select(vec![256, 300, usize::MAX])],
    );
    prop_oneof![
        8 => text_box_action().prop_map(Call::Perform),
        2 => testing::rect().prop_map(Call::Resize),
        1 => Just(Call::CursorPosition),
        1 => testing::text().prop_map(Call::Update),
        1 => testing::text().prop_map(Call::OpenBuffer),
        1 => min_digits.prop_map(Call::SetMinDigits),
        1 => (max_width, tab_width).prop_map(|(max_width, tab_width)| Call::SetLayout {
            max_width,
            tab_width,
        }),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        start in testing::rect(),
        initial in testing::text(),
        calls in collection::vec(call(), 0..40),
    ) {
        let mut scratch = Scratch::new(start, &Config::default()).unwrap();
        scratch.open_buffer(Buffer::from(initial.as_str()), Highlighter::new());

        for call in calls {
            call.run(&mut scratch);
            scratch.check_invariants();
        }
    }
}
