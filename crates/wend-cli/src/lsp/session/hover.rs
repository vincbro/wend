//! What a hover request says and how its answer is read.

use az::SaturatingAs;
use lsp_types::Position;
use serde_json::Value;
use wend_core::{Rope, diagnostics::Unit, input::HoverAnswer};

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

/// Reads the response to a hover request.
pub(super) fn answer(message: &Value) -> HoverAnswer {
    if let Some(error) = message.get("error").filter(|error| !error.is_null()) {
        let said = error["message"].as_str().unwrap_or("no reason given");
        return HoverAnswer::Unavailable(format!("the language server answered: {said}").into());
    }
    let contents = &message["result"]["contents"];
    // A list is of marked strings, which are Markdown
    let (text, is_markdown) = if let Some(parts) = contents.as_array() {
        let parts: Vec<_> = parts
            .iter()
            .map(|part| marked(part).trim().to_owned())
            .filter(|part| !part.is_empty())
            .collect();
        (parts.join("\n\n"), true)
    } else {
        let is_plain = contents["kind"].as_str() == Some("plaintext");
        (marked(contents).trim().to_owned(), !is_plain)
    };
    if text.is_empty() {
        HoverAnswer::Nothing
    } else {
        HoverAnswer::Docs {
            text: text.into(),
            is_markdown,
        }
    }
}

/// The text of markup content or of a marked string, in Markdown when it is not plain. A marked
/// string is a string, which is Markdown, or a language and the code in it, which becomes a
/// fenced block.
fn marked(part: &Value) -> String {
    if let Some(text) = part.as_str() {
        return text.to_owned();
    }
    let value = part["value"].as_str().unwrap_or_default();
    match part["language"].as_str() {
        Some(language) if !value.trim().is_empty() => format!("```{language}\n{value}\n```"),
        _ => value.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn at(text: &str, unit: Unit, at: usize) -> Option<(u32, u32)> {
        position(&Rope::from(text), unit, at).map(|at| (at.line, at.character))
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

    fn of(result: &Value) -> HoverAnswer {
        answer(&json!({"id": 3, "result": result}))
    }

    #[test]
    fn markup_is_read() {
        let result = json!({"contents": {"kind": "markdown", "value": "`fn main()`\n"}});
        assert_eq!(of(&result), docs("`fn main()`", true));
    }

    #[test]
    fn plain_text_is_said_to_be_plain() {
        let result = json!({"contents": {"kind": "plaintext", "value": "a *b*"}});
        assert_eq!(of(&result), docs("a *b*", false));
    }

    fn docs(text: &str, is_markdown: bool) -> HoverAnswer {
        HoverAnswer::Docs {
            text: text.into(),
            is_markdown,
        }
    }

    #[test]
    fn marked_strings_are_read_one_or_many() {
        let one = json!({"contents": "text"});
        assert_eq!(of(&one), docs("text", true));
        let many = json!({"contents": [{"language": "rust", "value": "fn a()"}, "", "docs"]});
        assert_eq!(of(&many), docs("```rust\nfn a()\n```\n\ndocs", true));
    }

    #[test]
    fn an_answer_with_no_text_is_nothing() {
        assert_eq!(of(&Value::Null), HoverAnswer::Nothing);
        assert_eq!(of(&json!({"contents": " \n"})), HoverAnswer::Nothing);
        assert_eq!(of(&json!({"contents": []})), HoverAnswer::Nothing);
    }

    #[test]
    fn an_error_says_why() {
        let message = json!({"id": 3, "error": {"code": -32801, "message": "content modified"}});
        assert_eq!(
            answer(&message),
            HoverAnswer::Unavailable("the language server answered: content modified".into())
        );
    }
}
