//! A text box with the syntax of its text held next to it, for what changes the two together: the
//! owner of a box that shows code keeps a [`Highlighter`] beside the box, and this is the two for
//! as long as one call lasts.
//!
//! The text and the text box know no syntax. What the syntax gives the text to draw is set by the
//! highlighter, between the text being laid out and drawn (`TextBox::painted`).

use std::{mem, num::NonZeroUsize, sync::Arc};

use wend_text::buffer::Buffer;

use crate::{
    syntax,
    syntax::{Grammar, Highlighter, LanguageTag, Loader},
    text_box::TextBox,
};

/// A text box and the highlighter of its buffer, which are one thing: a call that changes what
/// one of them shows is a call of both. After every call the highlighter is of the buffer the
/// box shows (`Highlighter::check_follows`, which a pair that isn't fails in a debug build).
///
/// It is the way to change the buffer of a box that has a highlighter: the owner doesn't give out
/// its box, only this, which has no call that swaps the buffer and leaves the highlighter.
pub(crate) struct Highlighted<'a> {
    text_box: &'a mut TextBox,
    highlighter: &'a mut Highlighter,
}

impl<'a> Highlighted<'a> {
    pub(crate) fn new(text_box: &'a mut TextBox, highlighter: &'a mut Highlighter) -> Self {
        Self {
            text_box,
            highlighter,
        }
    }

    /// The buffer the box shows, which the highlighter is of.
    pub(crate) fn buffer(&self) -> &Buffer {
        self.text_box.text().buffer()
    }

    /// Sets how wide a tab is in the text, which the language of the text may say.
    pub(crate) fn set_tab_width(&mut self, width: NonZeroUsize) {
        self.text_box.text_mut().set_tab_width(width);
    }

    /// Sets the language the text is written in, see `Highlighter::set_language`. The box is
    /// drawn again, since what it shows may not be the same.
    pub(crate) fn set_language(&mut self, language: Option<LanguageTag>) {
        self.highlighter.set_language(language);
        self.text_box.text_mut().mark_dirty();
    }

    /// Gives the highlighter `grammar`, see `Highlighter::attach`.
    pub(crate) fn attach(&mut self, grammar: &Arc<Grammar>) {
        self.highlighter.attach(grammar);
        self.text_box.text_mut().mark_dirty();
    }

    /// The names of the languages the text uses that nothing has said what they mean yet, see
    /// `Highlighter::waiting_injections`.
    pub(crate) fn waiting_injections(&self) -> impl Iterator<Item = &str> {
        self.highlighter.waiting_injections()
    }

    /// Says which grammar the language `name` is written with, see
    /// `Highlighter::resolve_injection`.
    pub(crate) fn resolve_injection(&mut self, name: &str, grammar: Option<&Arc<Grammar>>) {
        self.highlighter.resolve_injection(name, grammar);
        self.text_box.text_mut().mark_dirty();
    }

    /// Brings the syntax up to date with the text, see `Highlighter::reparse`. The box is drawn
    /// again when the parse changed what it highlights: nothing else says so to a box that is
    /// not dirty, such as one whose grammar a parse followed.
    pub(crate) fn reparse(&mut self, loader: &mut Loader) -> syntax::Result<()> {
        let may_differ = self
            .highlighter
            .reparse(self.text_box.text().buffer(), loader)?;
        if may_differ {
            self.text_box.text_mut().mark_dirty();
        }
        Ok(())
    }

    /// Shows `buffer` from its start, which `highlighter` is the highlighter of, and gives back
    /// the buffer shown until now and its highlighter, which belong together.
    pub(crate) fn open(
        &mut self,
        buffer: Buffer,
        mut highlighter: Highlighter,
    ) -> (Buffer, Highlighter) {
        let old_buffer = self.text_box.open_buffer(buffer);
        // The box cleared its layers, which a highlighter that made the words of this buffer
        // once would otherwise think are still there
        highlighter.forget();
        let old_highlighter = mem::replace(self.highlighter, highlighter);
        self.check_invariants();
        (old_buffer, old_highlighter)
    }

    /// Checks the rules the pair keeps. Debug builds only.
    pub(crate) fn check_invariants(&self) {
        self.highlighter.check_follows(self.buffer());
    }
}

#[cfg(test)]
mod tests {
    use wend_term::{
        canvas::{Canvas, Element},
        frame::{CellPosition, Frame},
        theme::Tag,
    };

    use super::*;
    use crate::{
        probe,
        syntax::{highlighter::tests::epoch, tests as syntax_tests},
        text_box::tests::text_box,
    };

    /// Draws the box with its words pushed, as the owners of the two draw them.
    fn rendered(text_box: &mut TextBox, highlighter: &mut Highlighter) -> Frame {
        let rect = text_box.text().rect();
        let mut frame = Frame::new(rect.area, None);
        let theme = probe::theme();
        let mut canvas = Canvas::root(&mut frame, &theme);
        text_box.render_painted(rect, &mut canvas, |text| highlighter.push(text));
        frame
    }

    fn row_of(frame: &Frame, cols: u16) -> Vec<Tag> {
        (0..cols)
            .map(|col| probe::content(frame.get(CellPosition::new(col, 0))))
            .collect()
    }

    /// A highlighter of `source`, which is parsed as Rust.
    fn rust(source: &str) -> (Buffer, Highlighter, Loader) {
        let (mut loader, grammar) = syntax_tests::rust();
        let buffer = Buffer::from(source);
        let mut highlighter = Highlighter::new();
        highlighter.set_language(Some(LanguageTag::new("rust")));
        highlighter.attach(&grammar);
        highlighter.reparse(&buffer, &mut loader).unwrap();
        (buffer, highlighter, loader)
    }

    #[test]
    fn a_new_buffer_with_the_version_and_epoch_of_the_old_one_has_its_own_words() {
        let mut shown = text_box("", 20, 2);
        let (buffer, mut highlighter, _) = rust("fn a() {}");
        drop(shown.open_buffer(buffer));
        rendered(&mut shown, &mut highlighter);
        let (other, other_highlighter, _) = rust("let b = 1");
        assert_eq!(
            (other.version(), epoch(&other_highlighter)),
            (shown.text().buffer().version(), epoch(&highlighter)),
            "the two have been through as much"
        );

        let _old = Highlighted::new(&mut shown, &mut highlighter).open(other, other_highlighter);
        let frame = rendered(&mut shown, &mut highlighter);

        assert_eq!(
            row_of(&frame, 3),
            [Tag::Keyword, Tag::Keyword, Tag::Keyword],
            "the let of the new buffer"
        );
    }

    #[test]
    fn a_buffer_that_is_shown_again_with_its_highlighter_has_its_words_made_again() {
        let mut shown = text_box("", 20, 2);
        let mut highlighter = Highlighter::new();
        let (buffer, first, _) = rust("fn a() {}");
        drop(Highlighted::new(&mut shown, &mut highlighter).open(buffer, first));
        rendered(&mut shown, &mut highlighter);

        // Another document is shown, and then the first one again, as a scratch does
        let (buffer, first) = Highlighted::new(&mut shown, &mut highlighter)
            .open(Buffer::from("x"), Highlighter::new());
        drop(Highlighted::new(&mut shown, &mut highlighter).open(buffer, first));
        let frame = rendered(&mut shown, &mut highlighter);

        assert_eq!(
            row_of(&frame, 2),
            [Tag::Keyword, Tag::Keyword],
            "the box cleared its layers, and the highlighter knows it"
        );
    }

    #[test]
    fn opening_gives_back_the_buffer_and_the_highlighter_that_were_shown() {
        let mut shown = text_box("old", 20, 2);
        let mut highlighter = Highlighter::new();
        highlighter.set_language(Some(LanguageTag::new("rust")));

        let (old, old_highlighter) = Highlighted::new(&mut shown, &mut highlighter)
            .open(Buffer::from("new"), Highlighter::new());

        assert_eq!(old.rope().to_string(), "old");
        assert_eq!(old_highlighter.language(), Some(&LanguageTag::new("rust")));
        assert_eq!(shown.text().buffer().rope().to_string(), "new");
        assert_eq!(
            highlighter.language(),
            None,
            "the highlighter that came with it"
        );
    }

    #[test]
    fn a_language_and_a_parse_dirty_the_box_and_a_loaded_grammar_colors_it() {
        let mut shown = text_box("fn a() {}", 20, 2);
        let mut highlighter = Highlighter::new();
        let (mut loader, grammar) = syntax_tests::rust();
        rendered(&mut shown, &mut highlighter);
        assert!(!shown.is_dirty());

        let mut pair = Highlighted::new(&mut shown, &mut highlighter);
        pair.set_language(Some(LanguageTag::new("rust")));
        pair.attach(&grammar);
        pair.reparse(&mut loader).unwrap();

        assert!(shown.is_dirty(), "what it shows may be other than it was");
        let frame = rendered(&mut shown, &mut highlighter);
        assert_eq!(row_of(&frame, 2), [Tag::Keyword, Tag::Keyword]);
    }

    #[test]
    #[should_panic(expected = "a highlighter is of one buffer")]
    fn a_highlighter_that_followed_another_buffer_is_refused_though_the_version_is_the_same() {
        let mut shown = text_box("", 20, 2);
        let mut highlighter = Highlighter::new();
        // Both buffers are at version 0, so only which buffer it is tells them apart
        let (first, followed, _) = rust("fn a() {}");
        let second = Buffer::from("let b = 1");
        assert_eq!(first.version(), second.version());

        drop(Highlighted::new(&mut shown, &mut highlighter).open(second, followed));
    }

    #[test]
    fn a_highlighter_of_a_buffer_that_was_never_followed_is_taken_by_any() {
        let mut shown = text_box("", 20, 2);
        let mut highlighter = Highlighter::new();
        let mut fresh = Highlighter::new();
        fresh.set_language(Some(LanguageTag::new("rust")));

        let old = Highlighted::new(&mut shown, &mut highlighter).open(Buffer::from("a"), fresh);

        assert_eq!(old.0.rope().to_string(), "");
    }

    #[test]
    fn a_parse_that_has_something_to_do_draws_the_box_again_and_one_that_has_not_does_not() {
        let mut shown = text_box("let a = 1;", 20, 2);
        let mut highlighter = Highlighter::new();
        let (mut loader, grammar) = syntax_tests::rust();
        {
            let mut pair = Highlighted::new(&mut shown, &mut highlighter);
            pair.set_language(Some(LanguageTag::new("rust")));
            pair.attach(&grammar);
            pair.reparse(&mut loader).unwrap();
        }
        rendered(&mut shown, &mut highlighter);
        assert!(!shown.is_dirty());

        Highlighted::new(&mut shown, &mut highlighter)
            .reparse(&mut loader)
            .unwrap();
        assert!(!shown.is_dirty(), "the trees were up to date");

        shown.text_mut().insert('x');
        rendered(&mut shown, &mut highlighter);
        assert!(!shown.is_dirty());
        Highlighted::new(&mut shown, &mut highlighter)
            .reparse(&mut loader)
            .unwrap();
        assert!(
            shown.is_dirty(),
            "the new trees say other words than the old ones, which nothing else tells the box"
        );
    }
}
