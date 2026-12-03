use std::num::NonZeroUsize;

use serde::Deserialize;

/// How the frontend finds what the search overlay lists.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    /// A shell command that prints the files to list, one path per line, for the query in the
    /// environment variable `WEND_QUERY`. The core only carries it, the frontend runs it.
    pub files: Box<str>,
    /// The same for the text in the files, a line being `path:line:text`.
    pub text: Box<str>,
}

/// What the editor keeps of what it told, and how long each message stays on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Messages {
    /// How many messages are kept. Never zero, none could be shown.
    pub history: NonZeroUsize,
    pub info_seconds: u64,
    pub warning_seconds: u64,
    pub error_seconds: u64,
}

/// How the lines around a floating box are drawn, and the lines inside one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Border {
    #[default]
    Rounded,
    Square,
    Double,
    Thick,
}

/// How the view follows the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scroll {
    /// The rows kept between the cursor and the edge of the view while it scrolls.
    pub margin: usize,
}

/// How text is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Text {
    /// The columns between tab stops. Never zero, a tab would have no width.
    pub tab_width: NonZeroUsize,
}

/// What a language's table resolves to for the editor: how wide its text is and how wide a tab
/// is. A setting the frontend couldn't work out is none, and the editor keeps its default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LanguageSettings {
    /// The most columns of text a line has, which the text is centered at.
    pub max_width: Option<u16>,
    /// The columns between tab stops.
    pub tab_width: Option<NonZeroUsize>,
}

/// The columns at the left of the view that hold the line numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineNumbers {
    /// The fewest digits the numbers make room for, so the text only moves when a file
    /// passes that many digits of lines.
    pub min_digits: usize,
    /// The blank columns between the numbers and the text.
    pub padding: u16,
}
