use wend_term::theme::Tag;

/// The tag for a query capture name like `function.macro`. Only the part before the first dot
/// counts for most names, so `function.macro` is a `Function`. The names of text and markup are
/// the exception, as `text` and `markup` are no kind of their own, and the part after the dot
/// says what the text is: `text.title` and `markup.heading.1` are a `Heading`. None for names
/// that aren't about color, such as `injection.language`. A tag it gives is one of the syntax
/// tags, which the theme turns into a color, this crate never knows which.
pub(super) fn tag_of_capture(name: &str) -> Option<Tag> {
    let (kind, rest) = name.split_once('.').unwrap_or((name, ""));
    let part = rest.split_once('.').map_or(rest, |(part, _)| part);
    Some(match (kind, part) {
        ("text", "title") | ("markup", "heading") => Tag::Heading,
        ("text", "literal") | ("markup", "raw") => Tag::Raw,
        ("text", "uri" | "reference") | ("markup", "link") => Tag::Link,
        ("text", "emphasis") | ("markup", "italic") => Tag::Emphasis,
        ("text" | "markup", "strong") => Tag::Strong,
        ("attribute", _) => Tag::Attribute,
        ("comment", _) => Tag::Comment,
        ("constant", _) => Tag::Constant,
        ("constructor", _) => Tag::Constructor,
        ("escape", _) => Tag::Escape,
        ("function", _) => Tag::Function,
        ("keyword", _) => Tag::Keyword,
        ("label", _) => Tag::Label,
        ("operator", _) => Tag::Operator,
        ("property", _) => Tag::Property,
        ("punctuation", _) => Tag::Punctuation,
        ("string", _) => Tag::String,
        ("type", _) => Tag::TypeName,
        ("variable", _) => Tag::Variable,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dotted_name_highlights_as_its_first_part() {
        assert_eq!(tag_of_capture("function.macro"), Some(Tag::Function));
        assert_eq!(
            tag_of_capture("punctuation.bracket"),
            Some(Tag::Punctuation)
        );
        assert_eq!(
            tag_of_capture("keyword"),
            Some(Tag::Keyword),
            "a name with no dot works too"
        );
    }

    #[test]
    fn names_about_something_else_than_color_highlight_nothing() {
        assert_eq!(tag_of_capture("injection.language"), None);
        assert_eq!(tag_of_capture("_hidden"), None);
    }

    #[test]
    fn the_names_of_text_and_markup_say_what_the_text_is() {
        let names = [
            ("text.title", Tag::Heading),
            ("markup.heading", Tag::Heading),
            ("markup.heading.1", Tag::Heading),
            ("text.literal", Tag::Raw),
            ("markup.raw", Tag::Raw),
            ("markup.raw.block", Tag::Raw),
            ("text.uri", Tag::Link),
            ("text.reference", Tag::Link),
            ("markup.link", Tag::Link),
            ("markup.link.url", Tag::Link),
            ("text.emphasis", Tag::Emphasis),
            ("markup.italic", Tag::Emphasis),
            ("text.strong", Tag::Strong),
            ("markup.strong", Tag::Strong),
        ];
        for (name, tag) in names {
            assert_eq!(tag_of_capture(name), Some(tag), "{name}");
        }
    }

    #[test]
    fn text_and_markup_that_are_no_kind_highlight_nothing() {
        for name in ["text", "markup", "text.todo", "markup.list", "markup.quote"] {
            assert_eq!(tag_of_capture(name), None, "{name}");
        }
    }
}
