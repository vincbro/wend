//! Drives a buffer with random calls, checks its invariants after each one (S-INVARIANTS)
//! and compares its text with a plain `String` that gets the same edits.

use std::sync::Arc;

use crop::Rope;
use proptest::{collection, option, prelude::*};

use super::{Buffer, Error};
use crate::{
    syntax::{Grammar, LanguageTag, Loader, tests as syntax_tests},
    text_box::fuzz as text_box_fuzz,
};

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
    Save,
    /// A save that is answered later, of the given text, or of the one there when it is None.
    Saved(Option<String>),
    Update(Vec<u8>),
    SetLanguage(Option<&'static str>),
    Attach,
    Reparse,
    TakeChanges,
}

/// The text of an edit: mostly what any text box takes, and often code with strings in it, so
/// that the overlay of strings that the grammar of the test has always has something to parse.
fn edit_text() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => text_box_fuzz::text(),
        1 => Just("\"fn a() {}\"".to_owned()),
        1 => Just("let s = \"x\";".to_owned()),
        1 => Just("\"".to_owned()),
        1 => Just("fn a() {}".to_owned()),
    ]
}

fn call() -> impl Strategy<Value = Call> {
    let language = prop_oneof![Just(None), Just(Some("rust")), Just(Some("other"))];
    // Mostly text, sometimes bytes that aren't UTF-8
    let bytes = prop_oneof![
        4 => text_box_fuzz::text().prop_map(String::into_bytes),
        1 => collection::vec(any::<u8>(), 0..16),
    ];
    prop_oneof![
        8 => (any::<usize>(), any::<usize>(), edit_text())
            .prop_map(|(at, len, text)| Call::Edit { at, len, text }),
        1 => Just(Call::Revert),
        1 => Just(Call::Save),
        1 => option::of(text_box_fuzz::text()).prop_map(Call::Saved),
        1 => bytes.prop_map(Call::Update),
        1 => language.prop_map(Call::SetLanguage),
        1 => Just(Call::Attach),
        1 => Just(Call::Reparse),
        2 => Just(Call::TakeChanges),
    ]
}

/// Parses `buffer` and does with a language the text names what the editor does: says what it is,
/// which is the Rust grammar, and parses again.
fn settle(buffer: &mut Buffer, loader: &mut Loader, grammar: &Arc<Grammar>) {
    buffer.reparse(loader).unwrap();
    loop {
        let waiting: Vec<String> = buffer.waiting_injections().map(str::to_owned).collect();
        if waiting.is_empty() {
            return;
        }
        for name in waiting {
            buffer.resolve_injection(&name, Some(grammar));
        }
        buffer.reparse(loader).unwrap();
    }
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
    /// Checks that the highlights of the buffer, once it is parsed, are of the text that is there
    /// and not of text that is gone, and that they come in the order they start, whichever layer
    /// they are from.
    fn check_highlights(&self, buffer: &mut Buffer) {
        let len = self.text.len();
        let found: Vec<_> = buffer.highlights(0..len).collect();
        assert!(
            found.iter().all(|(bytes, _)| bytes.end <= len),
            "a parse leaves no tree of text that is gone, got {found:?} over {len} bytes"
        );
        assert!(
            found
                .windows(2)
                .all(|pair| pair[0].0.start <= pair[1].0.start),
            "the highlights of every layer are merged in the order they start, got {found:?}"
        );
    }

    fn run(&mut self, call: Call, buffer: &mut Buffer) {
        match call {
            Call::Edit { at, len, text } => {
                let start = snap(&self.text, at % (self.text.len() + 1));
                let end = snap(&self.text, (start + len % 8).min(self.text.len()));
                buffer.edit(start..end, &text);
                self.text.replace_range(start..end, &text);
                self.is_dirty |= start != end || !text.is_empty();
            }
            Call::TakeChanges => drop(buffer.take_changes()),
            Call::Revert => {
                buffer.revert();
                self.text.clone_from(&self.clean);
                self.is_dirty = false;
            }
            Call::Save => {
                let rope = buffer.save();
                assert_eq!(rope.to_string(), self.text, "save writes the text");
                self.clean.clone_from(&self.text);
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
            Call::SetLanguage(tag) => buffer.set_language(tag.map(LanguageTag::new)),
            Call::Attach => syntax_tests::with_rust_in_strings(|_, grammar| buffer.attach(grammar)),
            Call::Reparse => {
                syntax_tests::with_rust_in_strings(|loader, grammar| {
                    settle(buffer, loader, grammar);
                });
                self.check_highlights(buffer);
            }
        }
    }
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        initial in text_box_fuzz::text(),
        calls in collection::vec(call(), 0..40),
    ) {
        let mut buffer = Buffer::from_bytes(initial.as_bytes()).unwrap();
        let mut model = Model {
            text: initial.clone(),
            clean: initial,
            is_dirty: false,
        };

        for call in calls {
            let before = (buffer.rope().clone(), buffer.version());
            model.run(call, &mut buffer);
            buffer.check_invariants();
            prop_assert!(buffer.version() >= before.1, "the version never goes down");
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
