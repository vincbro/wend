use std::ops::Range;

use crate::{buffer::Buffer, frame::Content, input::Mode, text_box::TextBox};

/// Accumulates text alongside sorted, disjoint byte-range [`Content`] tints for [`TextBox::set_tints`].
#[derive(Debug, Default, Clone)]
pub(crate) struct StyledText {
    text: String,
    tints: Vec<(Range<usize>, Content)>,
}

impl StyledText {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn clear(&mut self) {
        self.text.clear();
        self.tints.clear();
    }

    pub(crate) fn push(&mut self, piece: &str) {
        self.text.push_str(piece);
    }

    pub(crate) fn push_styled(&mut self, piece: &str, content: Content) {
        if piece.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(piece);
        let end = self.text.len();
        self.tints.push((start..end, content));
    }

    pub(crate) fn newline(&mut self) {
        self.text.push('\n');
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn as_str(&self) -> &str {
        &self.text
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn tints(&self) -> &[(Range<usize>, Content)] {
        &self.tints
    }

    /// Replaces `text_box`'s buffer and tints with the accumulated text and keeps normal mode.
    pub(crate) fn apply(&self, text_box: &mut TextBox) {
        drop(text_box.open_buffer(Buffer::from(self.text.as_str())));
        text_box.set_tints(&self.tints);
        text_box.set_mode(Mode::Normal);
    }
}
