use wend_term::theme::Tag;
use wend_text::{
    Mode,
    buffer::Buffer,
    text::{Paint, PaintSource},
};

use crate::text_box::TextBox;

/// Accumulates text alongside sorted, disjoint [`Paint`]s of [`Tag`]s for `PaintSource::Tint`.
#[derive(Debug, Default, Clone)]
pub(crate) struct StyledText {
    text: String,
    paints: Vec<Paint>,
}

impl StyledText {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn clear(&mut self) {
        self.text.clear();
        self.paints.clear();
    }

    pub(crate) fn push(&mut self, piece: &str) {
        self.text.push_str(piece);
    }

    pub(crate) fn push_styled(&mut self, piece: &str, tag: Tag) {
        if piece.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(piece);
        let end = self.text.len();
        self.paints.push(Paint {
            range: start..end,
            tag,
        });
    }

    pub(crate) fn newline(&mut self) {
        self.text.push('\n');
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Replaces `text_box`'s buffer and paints with the accumulated text and keeps normal mode. It
    /// takes the box, not its text, so a box lent for the old text is taken back.
    ///
    /// The paints go to the box and are not kept here, so a `StyledText` is applied once, and
    /// `clear`ed before the next text is built.
    pub(crate) fn apply(&mut self, text_box: &mut TextBox) {
        drop(text_box.open_buffer(Buffer::from(self.text.as_str())));
        text_box
            .text_mut()
            .set_paints(PaintSource::Tint, &mut self.paints);
        text_box.text_mut().set_mode(Mode::Normal);
    }
}
