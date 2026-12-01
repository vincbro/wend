/// What a stretch of text is, as far as colors care. The frontend's theme turns it into a
/// color, the core never knows which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Highlight {
    Attribute,
    Comment,
    Constant,
    Constructor,
    Emphasis,
    Escape,
    Function,
    Heading,
    Keyword,
    Label,
    Link,
    Operator,
    Property,
    Punctuation,
    Raw,
    String,
    Strong,
    Type,
    Variable,
}

impl Highlight {
    /// The highlight for a query capture name like `function.macro`. Only the part before
    /// the first dot counts for most names, so `function.macro` is a `Function`. The names of
    /// text and markup are the exception, as `text` and `markup` are no kind of their own, and
    /// the part after the dot says what the text is: `text.title` and `markup.heading.1` are a
    /// `Heading`. None for names that aren't about color, such as `injection.language`.
    #[must_use]
    pub fn from_capture(name: &str) -> Option<Self> {
        let (kind, rest) = name.split_once('.').unwrap_or((name, ""));
        let part = rest.split_once('.').map_or(rest, |(part, _)| part);
        Some(match (kind, part) {
            ("text", "title") | ("markup", "heading") => Self::Heading,
            ("text", "literal") | ("markup", "raw") => Self::Raw,
            ("text", "uri" | "reference") | ("markup", "link") => Self::Link,
            ("text", "emphasis") | ("markup", "italic") => Self::Emphasis,
            ("text" | "markup", "strong") => Self::Strong,
            ("attribute", _) => Self::Attribute,
            ("comment", _) => Self::Comment,
            ("constant", _) => Self::Constant,
            ("constructor", _) => Self::Constructor,
            ("escape", _) => Self::Escape,
            ("function", _) => Self::Function,
            ("keyword", _) => Self::Keyword,
            ("label", _) => Self::Label,
            ("operator", _) => Self::Operator,
            ("property", _) => Self::Property,
            ("punctuation", _) => Self::Punctuation,
            ("string", _) => Self::String,
            ("type", _) => Self::Type,
            ("variable", _) => Self::Variable,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dotted_name_highlights_as_its_first_part() {
        assert_eq!(
            Highlight::from_capture("function.macro"),
            Some(Highlight::Function)
        );
        assert_eq!(
            Highlight::from_capture("punctuation.bracket"),
            Some(Highlight::Punctuation)
        );
        assert_eq!(
            Highlight::from_capture("keyword"),
            Some(Highlight::Keyword),
            "a name with no dot works too"
        );
    }

    #[test]
    fn names_about_something_else_than_color_highlight_nothing() {
        assert_eq!(Highlight::from_capture("injection.language"), None);
        assert_eq!(Highlight::from_capture("_hidden"), None);
    }

    #[test]
    fn the_names_of_text_and_markup_say_what_the_text_is() {
        let names = [
            ("text.title", Highlight::Heading),
            ("markup.heading", Highlight::Heading),
            ("markup.heading.1", Highlight::Heading),
            ("text.literal", Highlight::Raw),
            ("markup.raw", Highlight::Raw),
            ("markup.raw.block", Highlight::Raw),
            ("text.uri", Highlight::Link),
            ("text.reference", Highlight::Link),
            ("markup.link", Highlight::Link),
            ("markup.link.url", Highlight::Link),
            ("text.emphasis", Highlight::Emphasis),
            ("markup.italic", Highlight::Emphasis),
            ("text.strong", Highlight::Strong),
            ("markup.strong", Highlight::Strong),
        ];
        for (name, highlight) in names {
            assert_eq!(Highlight::from_capture(name), Some(highlight), "{name}");
        }
    }

    #[test]
    fn text_and_markup_that_are_no_kind_highlight_nothing() {
        for name in ["text", "markup", "text.todo", "markup.list", "markup.quote"] {
            assert_eq!(Highlight::from_capture(name), None, "{name}");
        }
    }
}
