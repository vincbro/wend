//! The tags: every look a cell can have, as one byte. A tag is the name of a rule of the theme,
//! and the theme turns it into a style when the cell is drawn, so a theme change repaints nothing
//! and a cell stays small. The list is closed, and a new tag needs a rule in every theme file.

/// What a tag says about a cell, and so which of the layers of a look it is written to. The
/// layers are drawn over each other in this order, the content at the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// What the text in the cell is: plain text, a keyword, a line number, a message.
    Content,
    /// What a language server finds wrong with the text.
    Diagnostic,
    /// The line the cursor is on.
    Line,
    /// The selection or a match of the search.
    Selected,
    /// The cursor.
    Cursor,
}

/// One look a cell can have, named as its rule in a theme file.
///
/// The tags of a tier are declared together, in the order of the layers. The four `Diagnostic*`
/// tags run from the worst to the mildest, so where several of them cover a cell the smallest one
/// is the one to draw.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum Tag {
    // Content
    #[default]
    Plain,
    LineNumber,
    CurrentLineNumber,
    Marker,
    /// The lines around a floating pane.
    Border,
    /// The status bar, apart from its mode.
    Status,
    /// The block of the status bar that names normal mode, and likewise for the others.
    StatusNormal,
    StatusSelect,
    StatusInsert,
    /// The count of errors in the status bar, and likewise for warnings.
    StatusError,
    StatusWarning,
    /// A line a preview says a change takes away, one it puts in, and the line that says where.
    DiffRemoved,
    DiffAdded,
    DiffHunk,
    /// A message that says something went wrong.
    Error,
    /// A message that says something went as the user asked.
    Info,
    /// A message that says something is not as it should be, and the editor goes on.
    Warning,
    /// The box under the cursor, for an error and likewise for the other severities.
    HoverError,
    HoverWarning,
    HoverInformation,
    HoverHint,
    /// The ghost text of a completion, what taking it would put at the cursor.
    Suggestion,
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
    TypeName,
    Variable,
    // Diagnostic, from the worst to the mildest
    DiagnosticError,
    DiagnosticWarning,
    DiagnosticInformation,
    DiagnosticHint,
    // Line
    CurrentLine,
    // Selected
    Selection,
    /// What select mode changes in the selection, over `Selection`, and likewise for insert.
    SelectionSelect,
    SelectionInsert,
    /// What the search's query matches.
    SearchMatch,
    // Cursor
    Cursor,
    /// What select mode changes in the cursor, over `Cursor`, and likewise for insert.
    CursorSelect,
    CursorInsert,
}

impl Tag {
    /// Every tag, in the order they are declared.
    pub const ALL: [Self; 53] = [
        Self::Plain,
        Self::LineNumber,
        Self::CurrentLineNumber,
        Self::Marker,
        Self::Border,
        Self::Status,
        Self::StatusNormal,
        Self::StatusSelect,
        Self::StatusInsert,
        Self::StatusError,
        Self::StatusWarning,
        Self::DiffRemoved,
        Self::DiffAdded,
        Self::DiffHunk,
        Self::Error,
        Self::Info,
        Self::Warning,
        Self::HoverError,
        Self::HoverWarning,
        Self::HoverInformation,
        Self::HoverHint,
        Self::Suggestion,
        Self::Attribute,
        Self::Comment,
        Self::Constant,
        Self::Constructor,
        Self::Emphasis,
        Self::Escape,
        Self::Function,
        Self::Heading,
        Self::Keyword,
        Self::Label,
        Self::Link,
        Self::Operator,
        Self::Property,
        Self::Punctuation,
        Self::Raw,
        Self::String,
        Self::Strong,
        Self::TypeName,
        Self::Variable,
        Self::DiagnosticError,
        Self::DiagnosticWarning,
        Self::DiagnosticInformation,
        Self::DiagnosticHint,
        Self::CurrentLine,
        Self::Selection,
        Self::SelectionSelect,
        Self::SelectionInsert,
        Self::SearchMatch,
        Self::Cursor,
        Self::CursorSelect,
        Self::CursorInsert,
    ];

    /// Which layer of a cell this tag is drawn in.
    #[must_use]
    pub const fn tier(self) -> Tier {
        match self {
            Self::Plain
            | Self::LineNumber
            | Self::CurrentLineNumber
            | Self::Marker
            | Self::Border
            | Self::Status
            | Self::StatusNormal
            | Self::StatusSelect
            | Self::StatusInsert
            | Self::StatusError
            | Self::StatusWarning
            | Self::DiffRemoved
            | Self::DiffAdded
            | Self::DiffHunk
            | Self::Error
            | Self::Info
            | Self::Warning
            | Self::HoverError
            | Self::HoverWarning
            | Self::HoverInformation
            | Self::HoverHint
            | Self::Suggestion
            | Self::Attribute
            | Self::Comment
            | Self::Constant
            | Self::Constructor
            | Self::Emphasis
            | Self::Escape
            | Self::Function
            | Self::Heading
            | Self::Keyword
            | Self::Label
            | Self::Link
            | Self::Operator
            | Self::Property
            | Self::Punctuation
            | Self::Raw
            | Self::String
            | Self::Strong
            | Self::TypeName
            | Self::Variable => Tier::Content,
            Self::DiagnosticError
            | Self::DiagnosticWarning
            | Self::DiagnosticInformation
            | Self::DiagnosticHint => Tier::Diagnostic,
            Self::CurrentLine => Tier::Line,
            Self::Selection | Self::SelectionSelect | Self::SelectionInsert | Self::SearchMatch => {
                Tier::Selected
            }
            Self::Cursor | Self::CursorSelect | Self::CursorInsert => Tier::Cursor,
        }
    }

    /// The name of the rule of this tag in a theme file. `StatusError` and `StatusWarning` are
    /// the status bar's colors with the rule of `error` and `warning` over them, so they have no
    /// rule of their own.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::LineNumber => "line_number",
            Self::CurrentLineNumber => "current_line_number",
            Self::Marker => "marker",
            Self::Border => "border",
            Self::Status => "status",
            Self::StatusNormal => "status_normal",
            Self::StatusSelect => "status_select",
            Self::StatusInsert => "status_insert",
            Self::StatusError => "status_error",
            Self::StatusWarning => "status_warning",
            Self::DiffRemoved => "diff_removed",
            Self::DiffAdded => "diff_added",
            Self::DiffHunk => "diff_hunk",
            Self::Error => "error",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::HoverError => "hover_error",
            Self::HoverWarning => "hover_warning",
            Self::HoverInformation => "hover_information",
            Self::HoverHint => "hover_hint",
            Self::Suggestion => "suggestion",
            Self::Attribute => "attribute",
            Self::Comment => "comment",
            Self::Constant => "constant",
            Self::Constructor => "constructor",
            Self::Emphasis => "emphasis",
            Self::Escape => "escape",
            Self::Function => "function",
            Self::Heading => "heading",
            Self::Keyword => "keyword",
            Self::Label => "label",
            Self::Link => "link",
            Self::Operator => "operator",
            Self::Property => "property",
            Self::Punctuation => "punctuation",
            Self::Raw => "raw",
            Self::String => "string",
            Self::Strong => "strong",
            Self::TypeName => "type_name",
            Self::Variable => "variable",
            Self::DiagnosticError => "diagnostic_error",
            Self::DiagnosticWarning => "diagnostic_warning",
            Self::DiagnosticInformation => "diagnostic_information",
            Self::DiagnosticHint => "diagnostic_hint",
            Self::CurrentLine => "current_line",
            Self::Selection => "selection",
            Self::SelectionSelect => "selection_select",
            Self::SelectionInsert => "selection_insert",
            Self::SearchMatch => "search_match",
            Self::Cursor => "cursor",
            Self::CursorSelect => "cursor_select",
            Self::CursorInsert => "cursor_insert",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// Where `tag` is declared. It names every tag, so a new one is a compile error here, at the
    /// list that has to hold it.
    fn declared_at(tag: Tag) -> usize {
        match tag {
            Tag::Plain => 0,
            Tag::LineNumber => 1,
            Tag::CurrentLineNumber => 2,
            Tag::Marker => 3,
            Tag::Border => 4,
            Tag::Status => 5,
            Tag::StatusNormal => 6,
            Tag::StatusSelect => 7,
            Tag::StatusInsert => 8,
            Tag::StatusError => 9,
            Tag::StatusWarning => 10,
            Tag::DiffRemoved => 11,
            Tag::DiffAdded => 12,
            Tag::DiffHunk => 13,
            Tag::Error => 14,
            Tag::Info => 15,
            Tag::Warning => 16,
            Tag::HoverError => 17,
            Tag::HoverWarning => 18,
            Tag::HoverInformation => 19,
            Tag::HoverHint => 20,
            Tag::Suggestion => 21,
            Tag::Attribute => 22,
            Tag::Comment => 23,
            Tag::Constant => 24,
            Tag::Constructor => 25,
            Tag::Emphasis => 26,
            Tag::Escape => 27,
            Tag::Function => 28,
            Tag::Heading => 29,
            Tag::Keyword => 30,
            Tag::Label => 31,
            Tag::Link => 32,
            Tag::Operator => 33,
            Tag::Property => 34,
            Tag::Punctuation => 35,
            Tag::Raw => 36,
            Tag::String => 37,
            Tag::Strong => 38,
            Tag::TypeName => 39,
            Tag::Variable => 40,
            Tag::DiagnosticError => 41,
            Tag::DiagnosticWarning => 42,
            Tag::DiagnosticInformation => 43,
            Tag::DiagnosticHint => 44,
            Tag::CurrentLine => 45,
            Tag::Selection => 46,
            Tag::SelectionSelect => 47,
            Tag::SelectionInsert => 48,
            Tag::SearchMatch => 49,
            Tag::Cursor => 50,
            Tag::CursorSelect => 51,
            Tag::CursorInsert => 52,
        }
    }

    #[test]
    fn a_tag_and_an_optional_tag_are_one_byte() {
        assert_eq!(size_of::<Tag>(), 1, "every cell carries several");
        assert_eq!(size_of::<Option<Tag>>(), 1, "a layer that may be empty");
    }

    #[test]
    fn all_lists_every_tag_once_in_the_order_they_are_declared() {
        assert_eq!(Tag::ALL.len(), 1 + declared_at(Tag::CursorInsert));
        for (index, tag) in Tag::ALL.into_iter().enumerate() {
            assert_eq!(declared_at(tag), index, "{tag:?}");
            assert_eq!(tag as usize, index, "{tag:?} is not where it is declared");
        }
    }

    #[test]
    fn every_tag_has_a_name_of_its_own_in_lower_snake_case() {
        let names: HashSet<_> = Tag::ALL.into_iter().map(Tag::name).collect();

        assert_eq!(names.len(), Tag::ALL.len(), "two tags are named alike");
        for name in names {
            assert!(
                name.bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
                "{name}"
            );
        }
    }

    #[test]
    fn the_tiers_follow_each_other_in_the_order_of_the_layers() {
        let order = [
            Tier::Content,
            Tier::Diagnostic,
            Tier::Line,
            Tier::Selected,
            Tier::Cursor,
        ];
        let mut tiers = Tag::ALL.map(Tag::tier).to_vec();
        tiers.dedup();

        assert_eq!(tiers, order, "a tag sits among the tags of another tier");
    }

    #[test]
    fn the_worst_diagnostic_is_the_smallest_tag() {
        let worst_first = [
            Tag::DiagnosticError,
            Tag::DiagnosticWarning,
            Tag::DiagnosticInformation,
            Tag::DiagnosticHint,
        ];

        assert!(worst_first.is_sorted_by(|earlier, later| earlier < later));
        assert!(worst_first.iter().all(|tag| tag.tier() == Tier::Diagnostic));
    }

    #[test]
    fn the_default_tag_is_plain() {
        assert_eq!(Tag::default(), Tag::Plain);
    }
}
