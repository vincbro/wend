//! Drives a buffer with random calls, checks its invariants after each one (S-INVARIANTS)
//! and compares its text with a plain `String` that gets the same edits.

use std::ops::Range;

use crop::Rope;
use proptest::{collection, option, prelude::*};

use super::{Buffer, Error, Point};
use crate::text::fuzz as text_fuzz;

/// One public call on a buffer, with its arguments. Edit ranges are fractions of the text
/// the buffer holds when the call runs, so they are always inside it.
#[derive(Debug, Clone)]
enum Call {
    Edit {
        at: usize,
        len: usize,
        text: String,
    },
    Revert,
    /// A save that is written, of the given text, or of the one there when it is None.
    Saved(Option<String>),
    Update(Vec<u8>),
    TakeChanges,
}

/// The text of an edit: mostly what any text box takes, and sometimes whole lines, for the rows
/// and columns of the edits to move.
fn edit_text() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => text_fuzz::text(),
        1 => Just("fn a() {}\n".to_owned()),
        1 => Just("\n\nx".to_owned()),
    ]
}

fn call() -> impl Strategy<Value = Call> {
    // Mostly text, sometimes bytes that aren't UTF-8
    let bytes = prop_oneof![
        4 => text_fuzz::text().prop_map(String::into_bytes),
        1 => collection::vec(any::<u8>(), 0..16),
    ];
    prop_oneof![
        8 => (any::<usize>(), any::<usize>(), edit_text())
            .prop_map(|(at, len, text)| Call::Edit { at, len, text }),
        1 => Just(Call::Revert),
        1 => option::of(text_fuzz::text()).prop_map(Call::Saved),
        1 => bytes.prop_map(Call::Update),
        2 => Just(Call::TakeChanges),
    ]
}

/// Moves `byte` back onto a char boundary of `text`.
fn snap(text: &str, mut byte: usize) -> usize {
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

/// What the text of a buffer must be, kept by the plain strings that get the same calls.
struct Model {
    text: String,
    clean: String,
    is_dirty: bool,
}

impl Model {
    /// Where `byte` is in `text`, by counting the line breaks before it.
    fn point_in(text: &str, byte: usize) -> Point {
        let before = &text[..byte];
        Point {
            row: before.matches('\n').count(),
            column: byte - before.rfind('\n').map_or(0, |at| at + 1),
        }
    }

    /// Checks that the edit the buffer listed last is the one that was made, with its rows and
    /// columns counted by hand in the text from before it and the text after it.
    fn check_located(&self, buffer: &Buffer, before: &str, range: &Range<usize>, text: &str) {
        let last = buffer
            .located_since(buffer.version() - 1)
            .expect("the edit that made the version is listed")
            .last()
            .copied()
            .expect("and it is the only one since");
        assert_eq!(
            last.change(),
            super::Change::new(range.start, range.len(), text.len())
        );
        assert_eq!(last.start(), Self::point_in(before, range.start));
        assert_eq!(last.old_end(), Self::point_in(before, range.end));
        assert_eq!(
            last.new_end(),
            Self::point_in(&self.text, range.start + text.len()),
            "the new end is measured in the text after the edit"
        );
    }

    fn run(&mut self, call: Call, buffer: &mut Buffer) {
        match call {
            Call::Edit { at, len, text } => {
                let start = snap(&self.text, at % (self.text.len() + 1));
                let end = snap(&self.text, (start + len % 8).min(self.text.len()));
                let before = self.text.clone();
                let version = buffer.version();
                buffer.edit(start..end, &text);
                self.text.replace_range(start..end, &text);
                self.is_dirty |= start != end || !text.is_empty();
                if buffer.version() > version {
                    self.check_located(buffer, &before, &(start..end), &text);
                }
            }
            Call::TakeChanges => drop(buffer.take_changes()),
            Call::Revert => {
                buffer.revert();
                self.text.clone_from(&self.clean);
                self.is_dirty = false;
            }
            Call::Saved(written) => {
                let written = written.unwrap_or_else(|| self.text.clone());
                buffer.saved(Rope::from(written.as_str()));
                self.is_dirty = self.text != written;
                self.clean = written;
            }
            Call::Update(bytes) => match str::from_utf8(&bytes) {
                Ok(new) => {
                    buffer.update(&bytes).unwrap();
                    self.clean = new.to_owned();
                    if !self.is_dirty {
                        self.text.clone_from(&self.clean);
                    }
                }
                Err(_) => assert!(
                    matches!(buffer.update(&bytes), Err(Error::InvalidUtf8)),
                    "bytes that aren't UTF-8 are refused"
                ),
            },
        }
    }
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        initial in text_fuzz::text(),
        calls in collection::vec(call(), 0..40),
    ) {
        let mut buffer = Buffer::from_bytes(initial.as_bytes()).unwrap();
        let mut model = Model {
            text: initial.clone(),
            clean: initial,
            is_dirty: false,
        };

        let id = buffer.id();
        for call in calls {
            let before = (buffer.rope().clone(), buffer.version());
            let replaces = matches!(call, Call::Revert | Call::Update(_));
            model.run(call, &mut buffer);
            buffer.check_invariants();
            prop_assert_eq!(buffer.id(), id, "no call makes it another buffer");
            prop_assert!(buffer.version() >= before.1, "the version never goes down");
            match buffer.located_since(before.1) {
                Some(edits) => prop_assert_eq!(
                    u64::try_from(edits.count()).unwrap(),
                    buffer.version() - before.1,
                    "one edit is listed for each version the text went up"
                ),
                None => prop_assert!(
                    replaces && buffer.version() > before.1,
                    "only a call that replaced the text leaves no edits to follow it by"
                ),
            }
            prop_assert!(
                buffer.version() > before.1 || *buffer.rope() == before.0,
                "the version goes up with every change of the text"
            );
            prop_assert_eq!(buffer.rope().to_string(), model.text.as_str(), "the text is what the edits made");
            prop_assert_eq!(
                buffer.is_dirty(),
                model.is_dirty,
                "dirty from the first edit until a revert or a save of the text"
            );
        }
    }
}
