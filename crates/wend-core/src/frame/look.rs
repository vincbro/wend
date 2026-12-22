use crate::theme::{Tag, Tier};

/// What a cell is, as layers drawn from the bottom up: the content, what is wrong with
/// it, the line the cursor is on over that, the selection or a match of the search over that, and
/// the cursor over all of it.
///
/// The elements only say which layers apply. The theme decides what each one changes, so a
/// selected keyword can keep its color. Every layer but the content is none when it doesn't
/// apply, and each holds only tags of its own tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Look {
    /// What the text in the cell is, a tag of the content tier.
    pub content: Tag,
    /// The worst of what a language server finds wrong with the grapheme in the cell.
    pub diagnostic: Option<Tag>,
    /// Set on every cell of the line the head is on, the blank cells to the end of each of its
    /// rows included.
    pub line: Option<Tag>,
    /// A match of the search, which `n` and `p` would select, or the selection with the tag of the
    /// mode of the text box it belongs to. It is one or the other, so a match that is selected is
    /// drawn as the selection.
    pub selected: Option<Tag>,
    /// Set on every cell of the grapheme under the head, while `Frame::cursor` is the one
    /// position where that grapheme starts. It holds the tag of the mode of the text box the head
    /// is in.
    pub cursor: Option<Tag>,
}

impl Look {
    /// Sets the layer `tag` belongs to, which is the content for a tag of the content tier.
    pub fn set(&mut self, tag: Tag) {
        match tag.tier() {
            Tier::Content => self.content = tag,
            Tier::Diagnostic => self.diagnostic = Some(tag),
            Tier::Line => self.line = Some(tag),
            Tier::Selected => self.selected = Some(tag),
            Tier::Cursor => self.cursor = Some(tag),
        }
    }
}

impl From<Tag> for Look {
    /// A look of `tag` alone, with no layer over it. A tag of the content tier is the content, any
    /// other is the layer it belongs to.
    fn from(tag: Tag) -> Self {
        let mut look = Self::default();
        look.set(tag);
        look
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_writes_the_layer_of_the_tier_of_the_tag() {
        let mut look = Look::default();
        look.set(Tag::DiagnosticHint);
        look.set(Tag::CurrentLine);
        look.set(Tag::SearchMatch);
        look.set(Tag::CursorInsert);

        assert_eq!(
            look,
            Look {
                content: Tag::Plain,
                diagnostic: Some(Tag::DiagnosticHint),
                line: Some(Tag::CurrentLine),
                selected: Some(Tag::SearchMatch),
                cursor: Some(Tag::CursorInsert),
            }
        );
    }

    #[test]
    fn a_later_tag_of_a_tier_replaces_the_one_before() {
        let mut look = Look::default();
        look.set(Tag::SearchMatch);
        look.set(Tag::SelectionSelect);

        assert_eq!(look.selected, Some(Tag::SelectionSelect));
    }

    #[test]
    fn set_writes_the_content_for_a_tag_of_the_content_tier() {
        let mut look = Look::default();
        look.set(Tag::Keyword);
        look.set(Tag::CurrentLine);

        assert_eq!(look.content, Tag::Keyword);
        assert_eq!(look.line, Some(Tag::CurrentLine));
    }

    #[test]
    fn a_look_from_a_tag_has_that_tag_in_the_layer_of_its_tier_and_nothing_else() {
        for tag in Tag::ALL {
            let mut expected = Look::default();
            expected.set(tag);

            assert_eq!(Look::from(tag), expected, "{tag:?}");
        }
        assert_eq!(Look::from(Tag::String).content, Tag::String);
        assert_eq!(Look::from(Tag::Selection).content, Tag::Plain);
        assert_eq!(Look::from(Tag::Selection).selected, Some(Tag::Selection));
    }

    #[test]
    fn a_look_stays_five_bytes() {
        assert_eq!(
            size_of::<Look>(),
            5,
            "every cell of every frame carries one"
        );
    }
}
