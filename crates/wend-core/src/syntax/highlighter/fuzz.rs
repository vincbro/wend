//! Drives a text box and the highlighter of its buffer with random calls and checks what is drawn
//! against the highlights of the text made from scratch (S-INVARIANTS).
//!
//! What is checked is what the highlighter is there for: that the words a frame has are the
//! highlights of the text it draws, whatever was typed, parsed, attached or named before it, and
//! that a frame with nothing changed asks the syntax for nothing and draws the same.
//!
//! Other buffers, each with a highlighter of its own, come and go as the documents of an editor do:
//! a pair that is shown is put away when another is opened (`Highlighted::open`), it is edited and
//! parsed while it is put away, and it is shown again, with the layer of words it had made for
//! text that the box has cleared since.

use proptest::{collection, prelude::*};
use wend_term::{
    canvas::Canvas,
    frame::{Frame, Rect},
    testing,
    theme::Tag,
};
use wend_text::{
    TextAction,
    buffer::Buffer,
    text::{Paint, PaintSource, flatten_latest, testing as text_testing},
};

use super::{Highlighter, tests::highlights};
use crate::{
    config::{Config, Target},
    highlighted::Highlighted,
    probe,
    syntax::{LanguageTag, tests as syntax_tests},
    text_box::TextBox,
};

/// How many pairs are put away at most, so one comes back often.
const PUT_AWAY: usize = 3;

/// One call on a text box and its highlighter, with its arguments.
#[derive(Debug, Clone)]
enum Call {
    Perform(TextAction),
    Resize(Rect),
    /// Draws the box with the words pushed between laying it out and drawing it, and checks it.
    Draw,
    Update(String),
    /// Shows another buffer, which comes with a highlighter of its own, that has the grammar of
    /// `rust` when it is true.
    OpenBuffer(String, bool),
    /// Shows a buffer that was put away, with the highlighter that was put away with it. Does
    /// nothing while there is none.
    Reopen(usize),
    /// Edits a buffer that is put away, which nobody draws.
    EditAway {
        which: usize,
        at: usize,
        len: usize,
        text: String,
    },
    /// Parses a buffer that is put away.
    ReparseAway(usize),
    /// Names the language of the text, which has no syntax until the grammar of `rust` is
    /// attached, and loses the one it has when it is another.
    Language(Option<&'static str>),
    /// Gives the highlighter the grammar of `rust`, which only a text of that language takes.
    Attach,
    /// Parses the text, which makes the layer of words different without any edit.
    Reparse,
    /// A tint, which the words are under.
    Tint(Vec<(usize, usize, Tag)>),
}

/// The text box and its highlighter, which `Call`s are made on, and the pairs put away.
struct Pair {
    text_box: TextBox,
    highlighter: Highlighter,
    away: Vec<(Buffer, Highlighter)>,
    /// Whether the last draw made the layer of words again.
    remade: bool,
}

/// Moves `byte` back onto a char boundary of `text`.
fn snap(text: &str, mut byte: usize) -> usize {
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

impl Pair {
    /// Shows `buffer` with `highlighter` and puts away what was shown.
    fn show(&mut self, buffer: Buffer, highlighter: Highlighter) {
        let old =
            Highlighted::new(&mut self.text_box, &mut self.highlighter).open(buffer, highlighter);
        self.away.push(old);
        if self.away.len() > PUT_AWAY {
            self.away.remove(0);
        }
    }

    /// Lays the box out, has the highlighter push the words and draws.
    fn draw(&mut self) -> Frame {
        let rect = self.text_box.text().rect();
        let mut frame = Frame::new(rect.area, None);
        let theme = probe::theme();
        let mut canvas = Canvas::root(&mut frame, &theme);
        let highlighter = &mut self.highlighter;
        let mut remade = false;
        self.text_box.render_painted(rect, &mut canvas, |text| {
            remade = highlighter.made.as_ref() != Some(&highlighter.made_for(text));
            highlighter.push(text);
        });
        self.remade = remade;
        frame
    }

    fn run(&mut self, call: Call) {
        match call {
            Call::Perform(action) => self.text_box.text_mut().perform(action),
            Call::Resize(rect) => self.text_box.text_mut().resize(rect),
            Call::Draw => {
                let frame = self.draw();
                self.check_drawn(&frame);
                let words =
                    text_testing::paints_of(self.text_box.text(), PaintSource::Words).to_vec();
                let again = self.draw();
                assert!(
                    !self.remade,
                    "a frame with nothing changed asks the syntax for nothing"
                );
                assert_eq!(
                    text_testing::paints_of(self.text_box.text(), PaintSource::Words),
                    words
                );
                let tags = |frame: &Frame| -> Vec<Tag> {
                    frame.iter().map(|(_, cell)| probe::content(cell)).collect()
                };
                assert_eq!(tags(&frame), tags(&again), "and draws the same");
            }
            Call::Update(text) => self.text_box.update(text.as_bytes()).unwrap(),
            Call::OpenBuffer(text, with_syntax) => {
                let mut highlighter = Highlighter::new();
                if with_syntax {
                    highlighter.set_language(Some(LanguageTag::new("rust")));
                    syntax_tests::with_rust_in_strings(|_, grammar| highlighter.attach(grammar));
                }
                self.show(Buffer::from(text.as_str()), highlighter);
            }
            Call::Reopen(which) => {
                if self.away.is_empty() {
                    return;
                }
                let (buffer, highlighter) = self.away.remove(which % self.away.len());
                self.show(buffer, highlighter);
            }
            Call::EditAway {
                which,
                at,
                len,
                text,
            } => {
                if self.away.is_empty() {
                    return;
                }
                let at_index = which % self.away.len();
                let buffer = &mut self.away[at_index].0;
                let before = buffer.rope().to_string();
                let start = snap(&before, at % (before.len() + 1));
                let end = snap(&before, (start + len % 12).min(before.len()));
                buffer.edit(start..end, &text);
            }
            Call::ReparseAway(which) => {
                if self.away.is_empty() {
                    return;
                }
                let at_index = which % self.away.len();
                let (buffer, highlighter) = &mut self.away[at_index];
                syntax_tests::with_rust_in_strings(|loader, _| {
                    highlighter.reparse(buffer, loader).unwrap();
                });
            }
            Call::Language(tag) => {
                Highlighted::new(&mut self.text_box, &mut self.highlighter)
                    .set_language(tag.map(LanguageTag::new));
            }
            Call::Attach => {
                syntax_tests::with_rust_in_strings(|_, grammar| {
                    Highlighted::new(&mut self.text_box, &mut self.highlighter).attach(grammar);
                });
            }
            Call::Reparse => syntax_tests::with_rust_in_strings(|loader, _| {
                Highlighted::new(&mut self.text_box, &mut self.highlighter)
                    .reparse(loader)
                    .unwrap();
            }),
            Call::Tint(paints) => {
                let mut layer = text_testing::layer_of(&paints);
                self.text_box
                    .text_mut()
                    .set_paints(PaintSource::Tint, &mut layer);
            }
        }
    }

    /// Checks the layer of words, which was just drawn into `frame`, against the highlights of
    /// the buffer made from scratch, which no cache has been through: the layer is those, made
    /// apart, and every glyph is drawn as the last of the highlights that cover its byte, under a
    /// tint.
    fn check_drawn(&self, frame: &Frame) {
        let text = self.text_box.text();
        let mut fresh = self.highlighter.clone();
        let highlights: Vec<_> =
            highlights(&mut fresh, text.buffer(), text.visible_bytes()).collect();
        let mut expected = vec![];
        let paints = highlights.iter().map(|(range, tag)| Paint {
            range: range.clone(),
            tag: *tag,
        });
        flatten_latest(paints, &mut expected, &mut vec![]);
        assert_eq!(
            text_testing::paints_of(text, PaintSource::Words),
            expected,
            "the layer of words is the highlights made from scratch, with the nested ones apart"
        );
        let tints = text_testing::paints_of(text, PaintSource::Tint);
        for (at, start) in text_testing::glyph_cells(text) {
            if at.col >= frame.area().cols || at.row >= frame.area().rows {
                continue;
            }
            let word = highlights
                .iter()
                .rev()
                .find(|(range, _)| range.contains(&start))
                .map(|&(_, tag)| tag);
            let tint = tints
                .iter()
                .find(|paint| paint.range.contains(&start))
                .map(|paint| paint.tag);
            assert_eq!(
                probe::content(frame.get(at)),
                tint.or(word).unwrap_or(Tag::Plain),
                "the glyph at byte {start} is the tint over the last highlight that covers it"
            );
        }
    }

    fn check_invariants(&self) {
        self.text_box.check_invariants();
        self.highlighter.check_invariants();
        self.highlighter
            .check_follows(self.text_box.text().buffer());
        for (buffer, highlighter) in &self.away {
            highlighter.check_follows(buffer);
        }
    }
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        8 => text_testing::text_action().prop_map(Call::Perform),
        2 => testing::rect().prop_map(Call::Resize),
        4 => Just(Call::Draw),
        1 => prop_oneof![testing::text(), text_testing::code()].prop_map(Call::Update),
        2 => (prop_oneof![testing::text(), text_testing::code()], any::<bool>())
            .prop_map(|(text, with_syntax)| Call::OpenBuffer(text, with_syntax)),
        3 => any::<usize>().prop_map(Call::Reopen),
        2 => (any::<usize>(), any::<usize>(), any::<usize>(), prop_oneof![testing::text(), text_testing::code()])
            .prop_map(|(which, at, len, text)| Call::EditAway { which, at, len, text }),
        1 => any::<usize>().prop_map(Call::ReparseAway),
        1 => prop::sample::select(vec![None, Some("rust"), Some("other")]).prop_map(Call::Language),
        2 => Just(Call::Attach),
        3 => Just(Call::Reparse),
        1 => collection::vec((0..80usize, 0..8usize, text_testing::tag()), 0..4).prop_map(Call::Tint),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_draws_other_words_than_a_parse_of_the_text_has(
        start in testing::rect(),
        initial in prop_oneof![testing::text(), text_testing::code()],
        with_syntax in any::<bool>(),
        calls in collection::vec(call(), 0..40),
    ) {
        let mut pair = Pair {
            text_box: TextBox::new(start, &Config::default(), Target::TextBox).unwrap(),
            highlighter: Highlighter::new(),
            away: vec![],
            remade: false,
        };
        pair.show(Buffer::from(initial.as_str()), Highlighter::new());
        pair.away.clear();
        if with_syntax {
            // A syntax with no parse yet, so a parse is what the calls have to look forward to
            pair.run(Call::Language(Some("rust")));
            pair.run(Call::Attach);
        }
        pair.check_invariants();
        for call in calls {
            pair.run(call);
            pair.check_invariants();
        }
    }
}
