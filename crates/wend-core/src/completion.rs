//! What a language server offers to complete at the cursor, as the frontend hands it to the
//! editor, and how the editor ranks it against what is typed.
//!
//! Places are bytes of the document the request was made for, as in `actions`.

use crop::Rope;

use crate::{actions::TextEdit, syntax::Highlight};

/// Why a completion is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The user asked with a key.
    Manual,
    /// A character of a word was typed, so the words that start so are wanted.
    Word,
    /// This character was typed, which a server may take as the start of something to complete,
    /// such as a `.`. The frontend knows which ones it does, so none is told apart here.
    Typed(char),
    /// The list that was shown was incomplete, and what is typed since may make it complete.
    Incomplete,
}

/// What sort of thing an item is, as far as it is drawn differently.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ItemKind {
    Function,
    Field,
    Variable,
    Constant,
    Type,
    Module,
    Keyword,
    Snippet,
    #[default]
    Other,
}

impl ItemKind {
    /// The one character that stands for the kind in the menu.
    #[must_use]
    pub const fn glyph(self) -> char {
        match self {
            Self::Function => 'f',
            Self::Field => 'p',
            Self::Variable => 'v',
            Self::Constant => 'c',
            Self::Type => 't',
            Self::Module => 'm',
            Self::Keyword => 'k',
            Self::Snippet => 's',
            Self::Other => '.',
        }
    }

    /// The color of the glyph, as the code of that kind is colored.
    #[must_use]
    pub const fn highlight(self) -> Highlight {
        match self {
            Self::Function => Highlight::Function,
            Self::Field => Highlight::Property,
            Self::Variable => Highlight::Variable,
            Self::Constant => Highlight::Constant,
            Self::Type | Self::Module => Highlight::Type,
            Self::Keyword => Highlight::Keyword,
            Self::Snippet => Highlight::String,
            Self::Other => Highlight::Comment,
        }
    }
}

/// One thing a server offers to put at the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: Box<str>,
    pub kind: ItemKind,
    /// More of what it is, such as its type or signature.
    pub detail: Option<Box<str>>,
    /// What the typed text is matched against.
    pub filter: Box<str>,
    /// What the items are put in the order of among those that match as well.
    pub sort: Box<str>,
    /// Replaces the word typed so far, from its start, with what is to be there.
    pub edit: TextEdit,
    /// What else it changes, such as the import it needs. It doesn't overlap `edit`.
    pub extra: Box<[TextEdit]>,
    /// What the server is asked with to fill in `extra` and `detail` when the item is picked, for
    /// a server that leaves them out of the list. None once asked, or when there is no use.
    pub resolve: Option<Box<str>>,
}

/// What a server says more of an item, when asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub detail: Option<Box<str>>,
    pub extra: Box<[TextEdit]>,
}

/// What came of asking a language server what to complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionAnswer {
    /// What it offers, never empty. An incomplete list is one that more typing may make longer,
    /// so it is asked for again.
    Items {
        items: Box<[CompletionItem]>,
        is_incomplete: bool,
    },
    /// It offers nothing.
    Nothing,
    /// It could not be asked or could not answer, and why, in words for the user.
    Unavailable(Box<str>),
}

/// Whether `c` is part of a name that is completed, which is more than a word of the editor's
/// motions: `_` is in it.
#[must_use]
pub fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where the name that ends at byte `at` of `text` starts, which is `at` when none does.
#[must_use]
pub fn name_start(text: &Rope, at: usize) -> usize {
    let before = text.byte_slice(..at);
    let len: usize = before
        .chars()
        .rev()
        .take_while(|&c| is_name_char(c))
        .map(char::len_utf8)
        .sum();
    at - len
}

/// How well `typed` matches `filter`, the lower the better, none when it doesn't. What is typed
/// matches from the start of the text, whatever case it is in, or as letters that follow each
/// other in it.
#[must_use]
pub(crate) fn score(filter: &str, typed: &str) -> Option<u32> {
    if filter.starts_with(typed) {
        return Some(0);
    }
    let mut letters = filter.chars().flat_map(char::to_lowercase);
    let mut wanted = typed.chars().flat_map(char::to_lowercase).peekable();
    let count = u32::try_from(typed.chars().count()).unwrap_or(u32::MAX);
    let mut seen = 0_u32;
    let mut first = None;
    while let Some(want) = wanted.peek().copied() {
        let found = letters.next()?;
        seen += 1;
        if found == want {
            first.get_or_insert(seen);
            wanted.next();
        }
    }
    // The same letters from the start, in another case, are as good as it gets after exactly
    if first == Some(1) && seen == count {
        return Some(1);
    }
    // Then by how far in the match is done, which is how spread it is
    Some(2 + seen.min(1_000))
}

/// Replaces `shown` with the numbers of `items` that match `typed`, the best first, reusing
/// `scores` as scratch space. The ones that match as well are in the order of their sort text,
/// and then of the server's.
///
/// `typed_of` gives what has been typed for an item, since it is of the text from where the
/// item's own edit starts, or none when what is there is no longer a name.
pub(crate) fn rank<'a>(
    items: &[CompletionItem],
    mut typed_of: impl FnMut(&CompletionItem) -> Option<&'a str>,
    scores: &mut Vec<(u32, usize)>,
    shown: &mut Vec<usize>,
) {
    scores.clear();
    scores.extend(
        items
            .iter()
            .enumerate()
            .filter_map(|(at, item)| Some((score(&item.filter, typed_of(item)?)?, at))),
    );
    scores.sort_by(|(left_score, left), (right_score, right)| {
        left_score
            .cmp(right_score)
            .then_with(|| items[*left].sort.cmp(&items[*right].sort))
            .then_with(|| left.cmp(right))
    });
    shown.clear();
    shown.extend(scores.iter().map(|&(_, at)| at));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, sort: &str) -> CompletionItem {
        CompletionItem {
            label: label.into(),
            kind: ItemKind::default(),
            detail: None,
            filter: label.into(),
            sort: sort.into(),
            edit: TextEdit {
                range: 0..0,
                text: label.into(),
            },
            extra: Box::default(),
            resolve: None,
        }
    }

    #[test]
    fn what_is_typed_matches_from_the_start_in_any_case_or_as_following_letters() {
        assert_eq!(score("HashMap", "Hash"), Some(0), "exactly");
        assert_eq!(score("HashMap", "hash"), Some(1), "in another case");
        assert!(score("HashMap", "hm").is_some(), "as following letters");
        assert_eq!(score("HashMap", "xyz"), None);
        assert_eq!(score("ab", "abc"), None, "more than there is");
        assert_eq!(
            score("anything", ""),
            Some(0),
            "nothing typed matches everything"
        );
    }

    #[test]
    fn a_match_from_the_start_is_better_than_one_that_is_spread() {
        let near = score("hashmap", "hash").unwrap();
        let far = score("a_hash_map", "hash").unwrap();
        assert!(near < far);
    }

    #[test]
    fn the_better_match_comes_first_and_equals_keep_the_order_of_the_server() {
        let items = [
            item("my_hash", "3"),
            item("hash_b", "2"),
            item("Hash_a", "1"),
            item("hash_a", "1"),
            item("nothing", "0"),
        ];

        let mut scores = Vec::new();
        let mut ranked = Vec::new();
        rank(&items, |_| Some("hash"), &mut scores, &mut ranked);

        assert_eq!(
            ranked,
            [3, 1, 2, 0],
            "exact, then by sort text; the rest after"
        );
    }
}
