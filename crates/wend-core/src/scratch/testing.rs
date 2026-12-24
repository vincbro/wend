//! What the tests of the editor do to a scratch that nothing else does.

use std::ops::Range;

use wend_text::text::{Direction, Selection};

use super::Scratch;

/// Selects `range` of the text, the head on its last grapheme when `direction` is forward and on
/// its first when it is backward. An empty range puts the cursor at its start.
pub(crate) fn select(scratch: &mut Scratch, range: &Range<usize>, direction: Direction) {
    let text = scratch.text_box.text_mut();
    let selection = if range.is_empty() {
        Selection::point(range.start)
    } else {
        text.range_selection(range, direction)
    };
    text.reveal(selection);
}
