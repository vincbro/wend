//! The syntax of a text, held next to its buffer by whoever owns the two: the language the text is
//! written in, the grammar, the trees of the parse and the layer of words that the syntax
//! gives the text to draw.

use std::{ops::Range, sync::Arc};

use wend_term::theme::Tag;
use wend_text::{
    buffer::Buffer,
    text,
    text::{Paint, PaintSource, Text},
};

use super::{Grammar, LanguageTag, Loader, Result, Syntax, rope};

/// What the layer of words was made from. The highlights of a range of a buffer are the same for
/// as long as its version and the epoch of its syntax are, so a layer made from the same buffer,
/// version, epoch and bytes is the layer a new one would be.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Made {
    /// The `Buffer::id` of the buffer, since every buffer has a version of its own and a
    /// highlighter that is given another has the version of the first.
    buffer: u64,
    version: u64,
    epoch: u64,
    bytes: Range<usize>,
}

/// The buffer the trees were last moved to, and the version they were moved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Followed {
    buffer: u64,
    version: u64,
}

/// What a buffer's text is as code: its language, the syntax that parses it and the layer of
/// words made from it. It follows the buffer through the edits the buffer lists, and it is held
/// by whoever holds the buffer, which gives it the buffer in each call and moves the two
/// together: a highlighter of one buffer is of no other.
///
/// The language is the one the text is written in, whether or not its grammar is loaded yet. The
/// syntax is none for plain text and until the grammar of the language is attached. The epoch
/// says when the highlights of the text changed in a way its version doesn't: a syntax was
/// attached or dropped, a parse brought the trees up to date, and a language the text names was
/// resolved. The highlights of a range are the same for as long as both the version of the buffer
/// and the epoch are, which the fuzz test of
/// `wend-syntax` checks.
///
/// The layer of `PaintSource::Words` belongs to it. `push` makes the layer for the bytes in view
/// and keeps it while the buffer's version, the epoch and those bytes are what it was made from,
/// so a frame with nothing changed asks the syntax for nothing. Between an edit and the next
/// `push` the layer is the old one that the text moved along with the edit, so words keep their
/// colour while the text is typed.
///
/// After every public call the syntax, when there is one, is of the grammar of the language, the
/// epoch only goes up, and the buffer the syntax is at and the one the layer was made from are
/// the buffer that is given (the same `Buffer::id`) and never ahead of its version. A holder that
/// gives it another buffer gives it another highlighter, or the trees of one text are moved along
/// with the edits of another. `check_invariants` and `check_follows` check it.
#[derive(Debug, Clone, Default)]
pub struct Highlighter {
    language: Option<LanguageTag>,
    syntax: Option<Syntax>,
    epoch: u64,
    /// The buffer and version the trees were last moved to, none until the first call with the
    /// buffer after a syntax was attached, which has no tree to move.
    followed: Option<Followed>,
    /// What the layer of words was made from, none until it is made and again when the layer is
    /// not the one that was made (the text it is in is another).
    made: Option<Made>,
    /// The layer the next one is made in, and then the empty memory of the one it replaced.
    next_layer: Vec<Paint>,
    /// The paints that cover the byte flattening is at, see `text::flatten_latest`.
    open: Vec<(usize, Tag)>,
}

impl Highlighter {
    /// A highlighter of text in no language.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The language the text is written in, whether or not its grammar is loaded yet.
    #[must_use]
    pub fn language(&self) -> Option<&LanguageTag> {
        self.language.as_ref()
    }

    /// Sets the language the text is written in. A different language drops the syntax, which
    /// came from the old grammar, until the grammar of the new one is attached.
    pub fn set_language(&mut self, language: Option<LanguageTag>) {
        if language != self.language && self.syntax.take().is_some() {
            self.epoch += 1;
        }
        self.language = language;
        self.check_invariants();
    }

    /// Gives it `grammar` to parse and highlight with, if it is the grammar of its language.
    /// Anything else, and the grammar it already has, changes nothing.
    pub fn attach(&mut self, grammar: &Arc<Grammar>) {
        if self.language.as_ref() != Some(grammar.tag()) {
            return;
        }
        if self
            .syntax
            .as_ref()
            .is_some_and(|syntax| syntax.is_of(grammar))
        {
            return;
        }
        self.syntax = Some(Syntax::new(Arc::clone(grammar)));
        self.followed = None;
        self.epoch += 1;
        self.check_invariants();
    }

    /// The names of the languages the text uses that nothing has said what they mean yet, such
    /// as the `rust` of a fenced block of Markdown. The injections of the grammar find them when
    /// it parses.
    pub fn waiting_injections(&self) -> impl Iterator<Item = &str> {
        self.syntax.iter().flat_map(Syntax::waiting_injections)
    }

    /// Says which grammar the language `name` that the text uses is written with, none when no
    /// language has that name. The text of it is parsed from the next `reparse` on.
    pub fn resolve_injection(&mut self, name: &str, grammar: Option<&Arc<Grammar>>) {
        if let Some(syntax) = &mut self.syntax {
            syntax.resolve_injection(name, grammar);
            self.epoch += 1;
        }
        self.check_invariants();
    }

    /// Moves the trees along with the edits of `buffer` since they were last moved, in the order
    /// they were made, or throws them away when the text was replaced since or the edits are too
    /// old to be known.
    fn follow(&mut self, buffer: &Buffer) {
        self.check_follows(buffer);
        let Some(syntax) = &mut self.syntax else {
            return;
        };
        let now = Followed {
            buffer: buffer.id(),
            version: buffer.version(),
        };
        let Some(followed) = self.followed.replace(now) else {
            // A syntax that was just attached has no tree for the edits to move
            return;
        };
        if followed.buffer != now.buffer {
            // Not a buffer these trees were made from, which `check_follows` refuses in a debug
            // build. Where it isn't, the edits of the one are no way to the text of the other
            syntax.reset();
            return;
        }
        if followed.version == now.version {
            return;
        }
        match buffer.located_since(followed.version) {
            Some(edits) => {
                for located in edits {
                    syntax.apply(&rope::input_edit_of(located));
                }
            }
            None => syntax.reset(),
        }
    }

    /// Brings the trees up to date with `buffer`, the text this is of. Does nothing for plain
    /// text, or when the trees already are. Returns whether the highlights may differ now, which
    /// is when a parse had something to do, for whoever draws them to draw them again.
    pub fn reparse(&mut self, buffer: &Buffer, loader: &mut Loader) -> Result<bool> {
        self.follow(buffer);
        let epoch = self.epoch;
        let result = match &mut self.syntax {
            Some(syntax) => {
                // A parse of trees that are up to date does nothing, and the highlights stay
                self.epoch += u64::from(syntax.is_stale());
                loader.parse(buffer.rope(), syntax)
            }
            None => Ok(()),
        };
        self.check_follows(buffer);
        result.map(|()| self.epoch != epoch)
    }

    /// Gives the layer of `PaintSource::Words` of `text`, which is the text of the buffer this is
    /// of and has been laid out, the highlights of the bytes in view, as paints that are apart:
    /// where the highlights nest, the one that starts last is the one that is drawn.
    ///
    /// The layer is kept while the version of the buffer, the epoch and the bytes in view are
    /// what it was made from, so a frame with nothing changed (a cursor that moves, a mode that
    /// changes) asks the syntax for nothing. It is the only one that sets the layer, and `forget`
    /// says it is not the one that was made.
    pub fn push(&mut self, text: &mut Text) {
        let made = self.made_for(text);
        if self.made.as_ref() == Some(&made) {
            return;
        }
        self.follow(text.buffer());
        let Self {
            syntax,
            next_layer,
            open,
            ..
        } = self;
        let rope = text.buffer().rope();
        let highlights = syntax
            .as_mut()
            .map(|syntax| syntax.highlights(rope, made.bytes.clone()))
            .into_iter()
            .flatten()
            .map(|(range, tag)| Paint { range, tag });
        text::flatten_latest(highlights, next_layer, open);
        text.set_paints(PaintSource::Words, &mut self.next_layer);
        self.made = Some(made);
        self.check_follows(text.buffer());
    }
}

impl Highlighter {
    /// What a layer made now for `text`, as it is laid out, would be made from.
    fn made_for(&self, text: &Text) -> Made {
        Made {
            buffer: text.buffer().id(),
            version: text.buffer().version(),
            epoch: self.epoch,
            bytes: text.visible_bytes(),
        }
    }

    /// Says the layer of words is not the one that was made, since the text it is in was
    /// replaced or is another. The next `push` makes one. A holder that moves the buffer and its
    /// highlighter into another text calls it, since that clears the layers of the text.
    pub fn forget(&mut self) {
        self.made = None;
    }

    /// Checks the rules every public call has to leave the highlighter in that don't need the
    /// buffer. Debug builds only.
    ///
    /// # Panics
    ///
    /// In a debug build, if one of the rules of the type doesn't hold.
    pub fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        if let Some(syntax) = &self.syntax {
            syntax.check_invariants();
            assert!(
                self.language.as_ref() == Some(syntax.tag()),
                "set_language drops the syntax of another language and attach only takes the \
                 grammar of the language"
            );
        }
        assert!(
            self.made
                .as_ref()
                .is_none_or(|made| made.epoch <= self.epoch),
            "the epoch only goes up, and a layer is made from the epoch there was"
        );
    }

    /// Checks `check_invariants` and the rules that tie it to `buffer`, the text it is of: the
    /// trees and the layer of words are only made from that buffer, and never from a version it
    /// has not got to. Debug builds only.
    ///
    /// # Panics
    ///
    /// In a debug build, if one of the rules doesn't hold, such as a highlighter that was given
    /// another buffer than the one it followed.
    pub fn check_follows(&self, buffer: &Buffer) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.check_invariants();
        assert!(
            self.followed
                .is_none_or(|followed| followed.buffer == buffer.id())
                && self
                    .made
                    .as_ref()
                    .is_none_or(|made| made.buffer == buffer.id()),
            "a highlighter is of one buffer, and a holder that gives it another buffer gives it \
             another highlighter too"
        );
        assert!(
            self.followed
                .is_none_or(|followed| followed.version <= buffer.version())
                && self
                    .made
                    .as_ref()
                    .is_none_or(|made| made.version <= buffer.version()),
            "the trees and the layer of words are made from the buffer they are of, whose version \
             only goes up, and a holder that gives a highlighter another buffer forgets it"
        );
    }
}

/// What the tests of a holder of a highlighter read of it, which `crate::testing` hands out. It is
/// a child of this module, as what it reads is private.
#[cfg(any(test, feature = "testing"))]
pub(crate) mod testing {
    use std::ops::Range;

    use wend_term::theme::Tag;
    use wend_text::{buffer::Buffer, text::Text};

    use super::Highlighter;

    /// The epoch of `highlighter`, which says when its highlights changed in a way the version
    /// of its buffer doesn't.
    #[must_use]
    pub fn epoch(highlighter: &Highlighter) -> u64 {
        highlighter.epoch
    }

    /// Whether the layer of words is the one `text`, as it is laid out, needs, which is when a
    /// push keeps it.
    #[must_use]
    pub fn is_current(highlighter: &Highlighter, text: &Text) -> bool {
        highlighter.made.as_ref() == Some(&highlighter.made_for(text))
    }

    /// The highlights of the text of `buffer` that touch `bytes`, in the order they start, with
    /// the nested ones as they are. There are none for plain text, or before the first parse.
    pub fn highlights<'a>(
        highlighter: &'a mut Highlighter,
        buffer: &'a Buffer,
        bytes: Range<usize>,
    ) -> impl Iterator<Item = (Range<usize>, Tag)> + 'a {
        highlighter.follow(buffer);
        highlighter
            .syntax
            .as_mut()
            .map(|syntax| syntax.highlights(buffer.rope(), bytes))
            .into_iter()
            .flatten()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use wend_term::{
        canvas::Canvas,
        frame::{CellPosition, Frame},
        testing::probe,
    };
    use wend_text::{
        Mode, TextAction,
        buffer::Buffer,
        text::{Direction, Motion, testing},
    };

    use super::*;
    use crate::{
        Span,
        testing::{grammar, is_current, rust, with_rust_in_strings},
        tests::{Pair, rust_buffer},
    };

    /// The syntax of `highlighter`, none for plain text and until the grammar is attached.
    pub(crate) fn syntax_of(highlighter: &Highlighter) -> Option<&Syntax> {
        highlighter.syntax.as_ref()
    }

    /// A text of Rust code, the highlighter of its buffer and the loader that parses it, drawn
    /// the way a holder of the two draws them.
    struct Shown {
        text: Text,
        highlighter: Highlighter,
        loader: Loader,
        /// How many frames made the layer of words, counted by what a frame found before it
        /// pushed: a layer that isn't the one the text needs is made again.
        remade: usize,
    }

    impl Shown {
        /// A text of Rust code `cols` wide and `rows` tall with its syntax attached and parsed.
        fn rust(source: &str, cols: u16, rows: u16) -> Self {
            let (loader, grammar) = rust();
            let mut shown = Self {
                text: testing::text(source, cols, rows),
                highlighter: Highlighter::new(),
                loader,
                remade: 0,
            };
            shown
                .highlighter
                .set_language(Some(LanguageTag::new("rust")));
            shown.highlighter.attach(&grammar);
            shown.reparse();
            shown
        }

        /// A text in no language, which nothing is attached to.
        fn plain(source: &str, cols: u16, rows: u16) -> Self {
            Self {
                text: testing::text(source, cols, rows),
                highlighter: Highlighter::new(),
                loader: Loader::new().unwrap(),
                remade: 0,
            }
        }

        fn reparse(&mut self) {
            self.highlighter
                .reparse(self.text.buffer(), &mut self.loader)
                .unwrap();
        }

        /// Draws the text into a frame that is exactly as big as it is, the words pushed
        /// between laying it out and drawing it.
        fn rendered(&mut self) -> Frame {
            let rect = self.text.rect();
            let mut frame = Frame::new(rect.area, None);
            let theme = probe::theme();
            let mut canvas = Canvas::root(&mut frame, &theme);
            let cursor = self.text.lay_out(rect);
            self.remade += usize::from(!is_current(&self.highlighter, &self.text));
            self.highlighter.push(&mut self.text);
            self.text.draw(rect, cursor, &mut canvas);
            frame
        }

        fn words(&self) -> Vec<(usize, usize, Tag)> {
            testing::paints_of(&self.text, PaintSource::Words)
                .iter()
                .map(|paint| (paint.range.start, paint.range.end, paint.tag))
                .collect()
        }

        fn made(&self) -> usize {
            self.remade
        }
    }

    /// What the cells of the first row of `frame` are drawn as, up to the column `cols`.
    fn row_of(frame: &Frame, cols: u16) -> Vec<Tag> {
        (0..cols)
            .map(|col| probe::content(frame.get(CellPosition::new(col, 0))))
            .collect()
    }

    #[test]
    fn the_words_are_the_highlights_of_the_bytes_in_view() {
        let mut shown = Shown::rust("fn main() {}", 20, 2);

        shown.rendered();

        assert_eq!(
            shown
                .words()
                .into_iter()
                .filter(|&(start, ..)| start < 7)
                .collect::<Vec<_>>(),
            [(0, 2, Tag::Keyword), (3, 7, Tag::Function)]
        );
    }

    #[test]
    fn render_colors_the_highlighted_text() {
        let mut shown = Shown::rust("fn main() {}", 20, 2);

        let frame = shown.rendered();

        let is =
            |col: u16, content| probe::is_content(frame.get(CellPosition::new(col, 0)), content);
        let keyword = Tag::Keyword;
        assert!(is(0, keyword), "the f of fn");
        assert!(is(1, keyword), "the n of fn");
        assert!(is(2, Tag::Plain), "the space");
        assert!(is(3, Tag::Function), "the m of main");
    }

    #[test]
    fn a_tint_is_over_the_color_of_the_syntax() {
        let mut shown = Shown::rust("fn main() {}", 20, 2);
        shown.text.set_paints(
            PaintSource::Tint,
            &mut vec![Paint {
                range: 1..2,
                tag: Tag::Comment,
            }],
        );

        let frame = shown.rendered();

        let is =
            |col: u16, content| probe::is_content(frame.get(CellPosition::new(col, 0)), content);
        assert!(is(0, Tag::Keyword), "the f is only the syntax's");
        assert!(
            is(1, Tag::Comment),
            "the n has both, and the tint is over it"
        );
    }

    #[test]
    fn where_the_highlights_nest_the_one_that_starts_last_is_drawn() {
        // A string with an escape in it, which the string comes back after
        let mut shown = Shown::rust("\"a\\nb\"", 20, 2);

        let frame = shown.rendered();

        let layer = shown.words();
        assert!(
            layer.windows(2).all(|pair| pair[0].1 <= pair[1].0),
            "the layer is apart, got {layer:?}"
        );
        assert_eq!(
            row_of(&frame, 6),
            [
                Tag::String,
                Tag::String,
                Tag::Escape,
                Tag::Escape,
                Tag::String,
                Tag::String
            ]
        );
    }

    #[test]
    fn where_the_highlights_nest_the_innermost_is_drawn_whichever_tag_is_the_smaller() {
        // The attribute is the whole of the brackets, and what is inside has tags that come after
        // its own in the list, so a rule that took the smallest tag would paint it all as one
        let mut shown = Shown::rust("#[derive(Debug)]\nstruct A;", 20, 3);

        let frame = shown.rendered();

        let (attribute, punctuation) = (Tag::Attribute, Tag::Punctuation);
        let mut expected = vec![attribute, punctuation];
        expected.extend([attribute; 6]);
        expected.push(punctuation);
        expected.extend([Tag::Constructor; 5]);
        expected.extend([punctuation; 2]);
        assert_eq!(row_of(&frame, 16), expected);
    }

    #[test]
    fn a_wide_glyph_is_colored_and_its_tail_is_a_blank() {
        let mut shown = Shown::rust("\"a😀b\"", 20, 2);

        let frame = shown.rendered();

        let is = |col: u16, tag| probe::is_content(frame.get(CellPosition::new(col, 0)), tag);
        assert!(is(1, Tag::String), "the a");
        assert!(is(2, Tag::String), "the emoji");
        assert!(
            is(3, Tag::Plain),
            "the tail of the emoji is a blank, and has no color"
        );
        assert!(is(4, Tag::String), "the b");
    }

    #[test]
    fn the_words_of_wrapped_text_are_colored_row_after_row() {
        let mut shown = Shown::rust("fn a() {} fn b() {}", 10, 3);

        let frame = shown.rendered();

        let is = |col: u16, row: u16, tag| {
            probe::is_content(frame.get(CellPosition::new(col, row)), tag)
        };
        assert!(is(0, 0, Tag::Keyword), "the first fn");
        assert!(
            is(0, 1, Tag::Marker),
            "the marker of the wrapped row has none of it"
        );
        assert!(
            is(2, 1, Tag::Keyword),
            "the second fn, which wrapped to the next row"
        );
        assert!(is(3, 1, Tag::Keyword));
        assert!(is(5, 1, Tag::Function), "the b");
    }

    #[test]
    fn a_frozen_text_keeps_the_colors_of_its_words() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.text.set_frozen(true);

        let frame = shown.rendered();

        assert_eq!(row_of(&frame, 3), [Tag::Keyword, Tag::Keyword, Tag::Plain]);
    }

    #[test]
    fn a_text_with_no_syntax_has_no_words() {
        let mut shown = Shown::plain("fn a() {}", 20, 2);

        let frame = shown.rendered();

        assert_eq!(shown.words(), []);
        assert_eq!(row_of(&frame, 2), [Tag::Plain, Tag::Plain]);
    }

    #[test]
    fn a_frame_with_nothing_changed_does_not_ask_the_syntax_again() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();
        assert_eq!(shown.made(), 1, "the first frame makes the layer");

        // What a blink, a mode and a cursor that stays in view change is not what the words are
        shown.text.mark_dirty();
        shown.rendered();
        shown.text.set_mode(Mode::Insert);
        shown.rendered();
        shown
            .text
            .perform(TextAction::Motion(Motion::Horizontal(Direction::Forward)));
        shown.rendered();

        assert_eq!(shown.made(), 1, "the layer of the first frame is kept");
    }

    #[test]
    fn an_edit_makes_the_layer_again() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();

        shown.text.insert('x');
        shown.rendered();

        assert_eq!(shown.made(), 2);
    }

    #[test]
    fn scrolling_makes_the_layer_for_the_bytes_that_are_in_view() {
        let source = "fn a() {}\n".repeat(30);
        let mut shown = Shown::rust(&source, 20, 3);
        shown.rendered();
        let before = shown.words();

        shown
            .text
            .perform(TextAction::Motion(Motion::Page(Direction::Forward)));
        shown.rendered();

        assert_eq!(shown.made(), 2, "other bytes are in view");
        assert_ne!(shown.words(), before);
        let start = shown.text.visible_bytes().start;
        assert!(
            shown.words().iter().all(|&(_, end, _)| end > start),
            "the layer is of the bytes in view, and none that are scrolled past"
        );
    }

    #[test]
    fn a_parse_makes_the_layer_again_and_one_with_nothing_to_do_does_not() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();

        shown.reparse();
        shown.rendered();
        assert_eq!(
            shown.made(),
            1,
            "the trees were up to date, so the highlights are what they were"
        );

        shown.text.insert('x');
        shown.rendered();
        assert_eq!(shown.made(), 2);
        shown.reparse();
        shown.rendered();
        assert_eq!(
            shown.made(),
            3,
            "the parse made new trees, the version stayed"
        );
    }

    #[test]
    fn a_resolved_language_makes_the_layer_again_with_the_version_as_it_was() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();
        let version = shown.text.buffer().version();

        shown.highlighter.resolve_injection("rust", None);
        shown.rendered();

        assert_eq!(shown.text.buffer().version(), version);
        assert_eq!(
            shown.made(),
            2,
            "the epoch says the highlights may differ though the text does not"
        );
    }

    #[test]
    fn a_parse_that_fixes_the_words_changes_what_is_drawn() {
        let mut shown = Shown::rust("let a = 1;", 20, 2);
        // Typing a word in front of a keyword breaks the keyword until the next parse
        shown.text.insert('x');
        let before = row_of(&shown.rendered(), 4);

        shown.reparse();
        let after = row_of(&shown.rendered(), 4);

        assert_ne!(before, after, "the new trees say what the words are");
        assert_eq!(after[0], Tag::Plain, "the x is not a keyword");
    }

    #[test]
    fn the_words_follow_typing_while_the_syntax_is_behind() {
        let mut shown = Shown::rust("fn main() {}", 20, 2);
        shown.rendered();
        shown.text.select_range(&(5..5));

        // Typed into the middle of main, with no parse after it
        shown.text.insert('x');
        assert_eq!(
            shown
                .words()
                .into_iter()
                .filter(|&(start, ..)| start < 3)
                .collect::<Vec<_>>(),
            [(0, 2, Tag::Keyword)],
            "before the next frame the layer is the old one, moved along with the edit"
        );
        let frame = shown.rendered();

        let function = Tag::Function;
        assert_eq!(
            &row_of(&frame, 9)[..9],
            [
                Tag::Keyword,
                Tag::Keyword,
                Tag::Plain,
                function,
                function,
                function,
                function,
                function,
                Tag::Punctuation
            ],
            "the word that was typed in is still the function, at its new length"
        );
    }

    #[test]
    fn the_layer_moves_with_an_edit_before_the_next_frame() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();
        let before = shown.words();

        shown.text.select_range(&(0..0));
        shown.text.insert('x');
        shown.text.insert('y');

        let moved: Vec<_> = before
            .iter()
            .map(|&(start, end, tag)| (start + 2, end + 2, tag))
            .collect();
        assert_eq!(shown.words(), moved, "every word is two bytes on");
    }

    #[test]
    fn changing_the_language_takes_the_colors_away() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();

        shown
            .highlighter
            .set_language(Some(LanguageTag::new("python")));
        let frame = shown.rendered();

        assert_eq!(shown.words(), []);
        assert_eq!(row_of(&frame, 2), [Tag::Plain, Tag::Plain]);
        assert_eq!(
            shown.made(),
            2,
            "the version stayed, and the epoch said the highlights didn't"
        );
    }

    #[test]
    fn a_grammar_that_comes_after_the_text_colors_it() {
        let (loader, grammar) = rust();
        let mut shown = Shown::plain("fn a() {}", 20, 2);
        shown.loader = loader;
        shown
            .highlighter
            .set_language(Some(LanguageTag::new("rust")));
        shown.rendered();
        assert_eq!(shown.words(), []);

        shown.highlighter.attach(&grammar);
        shown.reparse();
        let frame = shown.rendered();

        assert_eq!(row_of(&frame, 2), [Tag::Keyword, Tag::Keyword]);
    }

    #[test]
    fn a_layer_the_text_cleared_is_made_again_once_the_highlighter_is_told() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();
        let before = shown.words();

        // The text shows the buffer again, which clears its layers as it does for any buffer
        let buffer = shown.text.buffer().clone();
        shown.text.open_buffer(buffer);
        assert_eq!(shown.words(), []);
        shown.highlighter.forget();
        shown.rendered();

        assert_eq!(shown.words(), before, "the words are made again");
        assert_eq!(shown.made(), 2);
    }

    #[test]
    fn an_update_with_the_text_it_has_keeps_the_words_and_makes_none() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();
        let before = shown.words();

        shown.text.update(b"fn a() {}").unwrap();
        let during = shown.words();
        let frame = shown.rendered();

        assert_eq!(during, before, "nothing was thrown away");
        assert_eq!(row_of(&frame, 2), [Tag::Keyword, Tag::Keyword]);
        assert_eq!(shown.made(), 1, "and nothing was asked of the syntax");
    }

    #[test]
    fn an_update_with_other_text_throws_the_words_away() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();

        shown.text.update(b"let a = 1;").unwrap();
        assert_eq!(
            shown.words(),
            [],
            "the new text has no edit for the layer to follow"
        );
        shown.reparse();
        let frame = shown.rendered();

        assert_eq!(
            row_of(&frame, 3),
            [Tag::Keyword, Tag::Keyword, Tag::Keyword]
        );
    }

    #[test]
    fn a_revert_of_edits_that_left_the_text_alone_keeps_the_words() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();
        shown.text.insert('x');
        shown.text.perform(TextAction::Delete);
        shown.rendered();
        let made = shown.made();
        let before = shown.words();

        shown.text.revert();
        let frame = shown.rendered();

        assert_eq!(shown.words(), before);
        assert_eq!(row_of(&frame, 2), [Tag::Keyword, Tag::Keyword]);
        assert_eq!(shown.made(), made, "the text is the one the words are of");
    }

    #[test]
    #[should_panic(expected = "made from the buffer they are of")]
    fn a_layer_made_from_a_buffer_that_is_ahead_of_this_one_is_refused() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();
        shown.highlighter.made.as_mut().unwrap().version += 1;

        shown.highlighter.check_follows(shown.text.buffer());
    }

    #[test]
    #[should_panic(expected = "a highlighter is of one buffer")]
    fn parsing_another_buffer_is_refused_though_its_version_is_the_same() {
        let (mut loader, pair) = rust_buffer("fn a() {}");
        let mut highlighter = pair.highlighter;
        let other = Buffer::from("fn a() {}");
        assert_eq!(other.version(), pair.buffer.version());

        drop(highlighter.reparse(&other, &mut loader));
    }

    #[test]
    #[should_panic(expected = "a highlighter is of one buffer")]
    fn a_layer_made_from_another_buffer_is_refused() {
        let mut shown = Shown::rust("fn a() {}", 20, 2);
        shown.rendered();
        let mut other = testing::text("fn a() {}", 20, 2);

        shown.highlighter.push(&mut other);
    }

    /// A pair of Rust code with the Rust grammar attached, and its loader.
    fn pair(text: &str) -> (Loader, Pair) {
        rust_buffer(text)
    }

    #[test]
    fn attach_takes_only_the_grammar_of_the_language() {
        let (_, grammar) = rust();
        let mut highlighter = Highlighter::new();

        highlighter.attach(&grammar);
        assert!(
            highlighter.syntax.is_none(),
            "a text with no language takes none"
        );

        highlighter.set_language(Some(LanguageTag::new("python")));
        highlighter.attach(&grammar);
        assert!(
            highlighter.syntax.is_none(),
            "nor the grammar of another language"
        );

        highlighter.set_language(Some(LanguageTag::new("rust")));
        highlighter.attach(&grammar);
        assert!(
            highlighter.syntax.is_some(),
            "its own language's grammar fits"
        );
    }

    #[test]
    fn attaching_the_same_grammar_again_keeps_the_tree() {
        let text = "fn a() {}";
        let (loader, mut pair) = pair(text);
        let grammar = Arc::clone(loader.grammar(&LanguageTag::new("rust")).unwrap());

        pair.attach(&grammar);

        assert_ne!(
            pair.highlights(0..text.len()).count(),
            0,
            "the parsed tree is still there"
        );
    }

    #[test]
    fn a_newer_load_of_the_language_replaces_the_syntax() {
        let text = "fn a() {}";
        let (mut loader, mut pair) = pair(text);
        let (wasm, highlights) =
            grammar::rust_grammar().expect("the grammar of the tests is built");
        let newer = loader
            .load(LanguageTag::new("rust"), &wasm, &highlights, b"", &[])
            .unwrap();

        pair.attach(&newer);

        assert_eq!(
            pair.highlights(0..text.len()).count(),
            0,
            "the old tree came from the old grammar, the new one has to parse"
        );
    }

    #[test]
    fn changing_the_language_drops_the_syntax_and_keeping_it_does_not() {
        let text = "fn a() {}";
        let (_, mut pair) = pair(text);

        pair.highlighter
            .set_language(Some(LanguageTag::new("rust")));
        assert_ne!(
            pair.highlights(0..text.len()).count(),
            0,
            "the same language keeps its tree"
        );

        pair.highlighter
            .set_language(Some(LanguageTag::new("python")));
        assert_eq!(
            pair.highlights(0..text.len()).count(),
            0,
            "another language starts without one"
        );
    }

    #[test]
    fn a_revert_and_a_new_file_both_leave_the_tree_to_a_new_parse() {
        let text = "fn a() {}";
        let (mut loader, mut pair) = pair(text);

        pair.edit(0..0, "x");
        pair.buffer.revert();
        assert_eq!(
            pair.highlights(0..text.len()).count(),
            0,
            "the undone edits weren't recorded, so the tree can't follow them"
        );
        pair.reparse(&mut loader).unwrap();
        assert_ne!(pair.highlights(0..text.len()).count(), 0, "parsed again");

        pair.update(b"fn b() {}").unwrap();
        assert_eq!(
            pair.highlights(0..text.len()).count(),
            0,
            "the new text has no edit for the tree to follow either"
        );
    }

    #[test]
    fn an_update_with_the_text_the_buffer_has_keeps_the_tree_and_the_epoch() {
        let text = "fn a() {}";
        let (mut loader, mut pair) = pair(text);
        let before = (pair.buffer.version(), pair.highlighter.epoch);

        pair.update(text.as_bytes()).unwrap();

        assert_eq!((pair.buffer.version(), pair.highlighter.epoch), before);
        assert_ne!(
            pair.highlights(0..text.len()).count(),
            0,
            "the tree is the one that was parsed"
        );
        pair.reparse(&mut loader).unwrap();
        assert_eq!(
            pair.highlighter.epoch, before.1,
            "and there was nothing to parse"
        );
    }

    #[test]
    fn a_revert_of_edits_that_cancel_out_keeps_the_tree() {
        let text = "fn a() {}";
        let (_, mut pair) = pair(text);
        pair.edit(0..0, "x");
        pair.edit(0..1, "");
        let before = (pair.buffer.version(), pair.highlighter.epoch);

        pair.buffer.revert();

        assert_eq!((pair.buffer.version(), pair.highlighter.epoch), before);
        assert_ne!(
            pair.highlights(0..text.len()).count(),
            0,
            "the tree followed the edits and is still there"
        );
    }

    #[test]
    fn the_epoch_goes_up_when_the_highlights_change_and_the_text_does_not() {
        let (mut loader, grammar) = rust();
        let buffer = Buffer::from("fn a() {}");
        let mut highlighter = Highlighter::new();
        let mut last = highlighter.epoch;
        let first = last;
        let mut rose = |highlighter: &Highlighter, what: &str| {
            assert!(highlighter.epoch > last, "{what} changes the highlights");
            last = highlighter.epoch;
        };

        highlighter.set_language(Some(LanguageTag::new("rust")));
        assert_eq!(
            highlighter.epoch, first,
            "a language that has no syntax yet"
        );
        highlighter.attach(&grammar);
        rose(&highlighter, "a syntax that is attached");
        highlighter.reparse(&buffer, &mut loader).unwrap();
        rose(&highlighter, "a parse of the first tree");
        highlighter.resolve_injection("rust", Some(&grammar));
        rose(&highlighter, "a language that is told what it is");
        highlighter.set_language(Some(LanguageTag::new("python")));
        rose(&highlighter, "a syntax that is dropped");
    }

    #[test]
    fn the_epoch_stays_when_the_highlights_do() {
        let (mut loader, grammar) = rust();
        let buffer = Buffer::from("fn a() {}");
        let mut highlighter = Highlighter::new();
        highlighter.set_language(Some(LanguageTag::new("rust")));
        highlighter.attach(&grammar);
        highlighter.reparse(&buffer, &mut loader).unwrap();
        let epoch = highlighter.epoch;

        highlighter.reparse(&buffer, &mut loader).unwrap();
        highlighter.attach(&grammar);
        highlighter.set_language(Some(LanguageTag::new("rust")));
        highlighter.set_language(None);
        let mut plain = Highlighter::new();
        plain.set_language(Some(LanguageTag::new("python")));
        plain.set_language(Some(LanguageTag::new("go")));
        plain.reparse(&buffer, &mut loader).unwrap();

        assert_eq!(
            plain.epoch, 0,
            "a text with no syntax has nothing that changes"
        );
        assert_eq!(
            highlighter.epoch,
            epoch + 1,
            "only dropping the syntax of the language moved it"
        );
    }

    /// The highlights of the whole text of `pair` and of a fresh parse of the same text.
    fn highlights_and_fresh(pair: &mut Pair, loader: &mut Loader) -> (Vec<Span>, Vec<Span>) {
        let len = pair.buffer.rope().byte_len();
        let found: Vec<_> = pair.highlights(0..len).collect();
        let mut fresh = Pair::new(&pair.buffer.rope().to_string(), Some("rust"));
        let grammar = Arc::clone(loader.grammar(&LanguageTag::new("rust")).unwrap());
        fresh.attach(&grammar);
        fresh.reparse(loader).unwrap();
        (found, fresh.highlights(0..len).collect())
    }

    #[test]
    fn edits_made_between_parses_are_followed_in_the_order_they_were_made() {
        let (mut loader, mut pair) = pair("fn a() {}\nfn b() {}\n");

        // Several edits of several kinds and places, with no parse between them
        pair.edit(3..4, "alpha");
        pair.edit(0..0, "// c\n");
        pair.edit(16..16, "\n\n");
        pair.edit(0..5, "");
        pair.edit(9..9, "x: u8");
        pair.reparse(&mut loader).unwrap();

        let (found, fresh) = highlights_and_fresh(&mut pair, &mut loader);
        assert_eq!(found, fresh, "as a parse of the text from scratch does");
    }

    #[test]
    fn a_highlighter_that_is_further_behind_than_the_buffer_remembers_starts_from_the_whole_text() {
        let (mut loader, mut pair) = pair("fn a() {}\n");

        // More edits than the buffer lists for a follower
        for _ in 0..1100 {
            pair.edit(0..0, "x");
        }
        pair.reparse(&mut loader).unwrap();

        let (found, fresh) = highlights_and_fresh(&mut pair, &mut loader);
        assert_eq!(found, fresh, "the trees were thrown away and parsed again");
    }

    #[test]
    fn a_language_the_text_names_waits_until_it_is_told_what_it_is() {
        with_rust_in_strings(|loader, grammar| {
            let text = "let s = \"fn a() {}\";";
            let mut pair = Pair::new(text, Some("rust"));
            pair.attach(grammar);
            pair.reparse(loader).unwrap();
            assert_eq!(
                pair.highlighter.waiting_injections().collect::<Vec<_>>(),
                ["inner"],
                "the injections of the grammar name a language nothing has resolved"
            );
            let before = pair.highlighter.epoch;
            let keywords = |pair: &mut Pair| {
                pair.highlights(0..text.len())
                    .filter(|(bytes, tag)| &text[bytes.clone()] == "fn" && *tag == Tag::Keyword)
                    .count()
            };
            let unresolved = keywords(&mut pair);

            pair.highlighter.resolve_injection("inner", Some(grammar));
            pair.reparse(loader).unwrap();

            assert_eq!(
                pair.highlighter.waiting_injections().count(),
                0,
                "it was told"
            );
            assert!(
                pair.highlighter.epoch > before,
                "and the highlights may differ"
            );
            assert!(
                keywords(&mut pair) > unresolved,
                "the code in the string is highlighted as code once its language is known"
            );
        });
    }
}
