//! Turning a place in a text into what a server counts in, and what it says back into one.

use az::SaturatingAs;
use lsp_types::Position;
use wend_core::{Rope, diagnostics::Unit};

/// Where byte `at` of `rope` is, as a server that counts in `unit` says it. None when `at` isn't
/// the start of a character or the end of the text.
pub(super) fn position(rope: &Rope, unit: Unit, at: usize) -> Option<Position> {
    if at > rope.byte_len() || !rope.is_char_boundary(at) {
        return None;
    }
    let line = rope.line_of_byte(at);
    let start = rope.byte_of_line(line);
    let before = rope.byte_slice(start..at);
    let column = match unit {
        Unit::Utf8 => before.byte_len(),
        Unit::Utf16 => before.chars().map(char::len_utf16).sum(),
    };
    Some(Position::new(
        line.saturating_as::<u32>(),
        column.saturating_as::<u32>(),
    ))
}

/// The byte of `rope` that `position` is, counting in `unit`. A line past the end is the end of
/// the text and a column past the end of its line is that end, as the protocol says. None when
/// it is in the middle of a character.
pub(super) fn offset(rope: &Rope, unit: Unit, position: Position) -> Option<usize> {
    let line = position.line as usize;
    if line >= rope.line_len() {
        return Some(rope.byte_len());
    }
    let start = rope.byte_of_line(line);
    let text = rope.line(line);
    let wanted = position.character as usize;
    let mut counted = 0;
    let mut bytes = 0;
    for c in text.chars() {
        if counted >= wanted {
            break;
        }
        counted += match unit {
            Unit::Utf8 => c.len_utf8(),
            Unit::Utf16 => c.len_utf16(),
        };
        bytes += c.len_utf8();
    }
    // Counting past the column means it was inside a character, and short of it the line ended
    (counted <= wanted).then_some(start + bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, unit: Unit, at: usize) -> Option<(u32, u32)> {
        position(&Rope::from(text), unit, at).map(|at| (at.line, at.character))
    }

    fn of(text: &str, unit: Unit, line: u32, column: u32) -> Option<usize> {
        offset(&Rope::from(text), unit, Position::new(line, column))
    }

    #[test]
    fn a_column_is_counted_in_the_unit_of_the_server() {
        let text = "a\né😀x";
        assert_eq!(at(text, Unit::Utf8, 8), Some((1, 6)));
        assert_eq!(at(text, Unit::Utf16, 8), Some((1, 3)));
    }

    #[test]
    fn the_end_of_the_text_has_a_position() {
        assert_eq!(at("", Unit::Utf16, 0), Some((0, 0)));
        assert_eq!(at("a\n", Unit::Utf16, 2), Some((1, 0)));
    }

    #[test]
    fn a_byte_inside_a_character_or_past_the_text_has_none() {
        assert_eq!(at("é", Unit::Utf8, 1), None);
        assert_eq!(at("a", Unit::Utf8, 2), None);
    }

    #[test]
    fn a_position_is_the_byte_it_came_from() {
        let text = "a\né😀x";
        for unit in [Unit::Utf8, Unit::Utf16] {
            for byte in [0, 1, 2, 4, 8, 9] {
                let place = position(&Rope::from(text), unit, byte).unwrap();
                assert_eq!(of(text, unit, place.line, place.character), Some(byte));
            }
        }
    }

    #[test]
    fn a_column_past_the_line_is_its_end_and_a_line_past_the_text_is_its_end() {
        assert_eq!(of("ab\ncd", Unit::Utf16, 0, 99), Some(2));
        assert_eq!(of("ab\ncd", Unit::Utf16, 7, 0), Some(5));
        assert_eq!(of("ab\n", Unit::Utf16, 1, 0), Some(3));
    }

    #[test]
    fn a_column_in_the_middle_of_a_character_has_none() {
        assert_eq!(of("😀", Unit::Utf16, 0, 1), None);
        assert_eq!(of("é", Unit::Utf8, 0, 1), None);
    }
}
