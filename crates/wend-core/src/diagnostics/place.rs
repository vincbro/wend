//! Turns the places a server gives into bytes of a text.

use crop::Rope;

use super::{Position, Unit};

/// Returns the byte `position` is at in `rope`, whose column counts `unit`. A column inside a
/// grapheme gives its start, one past its line the end of the line, and a line past the text
/// the end of the text. Walks the line, so this costs as much as the line is long.
pub(super) fn byte_of(rope: &Rope, position: Position, unit: Unit) -> usize {
    let line = position.line as usize;
    if line >= rope.line_len() {
        return rope.byte_len();
    }
    let mut byte = rope.byte_of_line(line);
    let mut left = position.column as usize;
    for grapheme in rope.line(line).graphemes() {
        let width = match unit {
            Unit::Utf8 => grapheme.len(),
            Unit::Utf16 => grapheme.encode_utf16().count(),
        };
        let Some(rest) = left.checked_sub(width) else {
            break;
        };
        left = rest;
        byte += grapheme.len();
    }
    byte
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_is_counted_in_its_unit_and_kept_in_the_text() {
        // `é` is 2 bytes and 1 unit of UTF-16, the crab 4 and 2, and `e\u{301}` is one grapheme
        let rope = Rope::from("é🦀x\r\ne\u{301}y\n");
        let at = |line, column, unit| byte_of(&rope, Position { line, column }, unit);

        assert_eq!(at(0, 3, Unit::Utf16), 6, "before the x");
        assert_eq!(at(0, 6, Unit::Utf8), 6, "the same place");
        assert_eq!(at(0, 2, Unit::Utf16), 2, "inside the crab is its start");
        assert_eq!(at(0, 99, Unit::Utf16), 7, "before the line break");
        assert_eq!(at(1, 1, Unit::Utf16), 9, "inside a grapheme is its start");
        assert_eq!(at(1, 2, Unit::Utf16), 12, "after it");
        assert_eq!(at(2, 0, Unit::Utf8), 14, "the line after the last break");
        assert_eq!(at(9, 9, Unit::Utf8), 14, "past the text");
        assert_eq!(
            byte_of(&Rope::new(), Position { line: 0, column: 1 }, Unit::Utf8),
            0
        );
    }
}
