//! What a hover request says and how its answer is read.

use serde_json::Value;
use wend_core::input::HoverAnswer;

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
