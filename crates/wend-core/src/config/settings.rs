use std::{num::NonZeroUsize, time::Duration};

use serde::Deserialize;

use crate::diagnostics::Severity;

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

/// Agent harness settings carried by the config for the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Harness {
    /// Where wend creates and reuses pooled worktrees. `None` means a `.wend-worktrees` sibling
    /// next to the repository.
    #[serde(default, deserialize_with = "super::runners::deserialize_non_empty")]
    pub worktree_dir: Option<Box<str>>,
    /// Default ACP runner (`agy` or `opencode`).
    pub runner: Box<str>,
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
    pub motion: Motion,
}

/// When the messages on screen move for one that comes or goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Motion {
    /// At the same time as it slides.
    #[default]
    Together,
    /// Before it slides in, and after it has slid out.
    InTurn,
}

/// A length of time in milliseconds, in the config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Millis(u64);

impl Millis {
    #[must_use]
    pub const fn new(millis: u64) -> Self {
        Self(millis)
    }

    #[must_use]
    pub const fn duration(self) -> Duration {
        Duration::from_millis(self.0)
    }

    /// Whether this is none, which turns what it is the time of off.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }
}

/// How long the animations take. A time of none turns that animation off, and the thing it is
/// of is just there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Animation {
    /// A window coming in.
    pub open: Millis,
    /// A window leaving.
    pub close: Millis,
    /// What is open changing size, such as the search as its results come.
    pub resize: Millis,
    /// A message sliding in.
    pub message_in: Millis,
    /// A message sliding out.
    pub message_out: Millis,
    /// The other messages making room for one.
    pub message_move: Millis,
    /// How long something that is waited for takes before it is covered with a spinner, so what
    /// comes at once flashes nothing. None covers it at once.
    pub loading_delay: Millis,
    /// How long a write takes before the status bar says it is being saved.
    pub saving_delay: Millis,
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

/// How what the language servers find wrong is shown in the text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostics {
    /// The least severe shown after the end of its line.
    pub inline: Level,
    /// The least severe shown in the box under the cursor.
    pub hover: Level,
    /// The least severe underlined.
    pub underline: Level,
    /// What is in front of the text after a line.
    pub marker: Box<str>,
    /// Whether that text says how many more the line has.
    pub show_count: bool,
    /// The blank columns between a line and its text, at least one.
    pub gap: u16,
    /// Whether a message says who found it, and the code it has.
    pub show_source: bool,
}

/// The boxes that float next to the cursor, whatever they say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hover {
    /// The most columns a box takes, its border included. Zero is as many as what it says needs.
    pub max_width: u16,
    /// The most rows a box takes, its border included. Zero is as many as what it says needs.
    pub max_height: u16,
}

/// The menu of what a language server offers to complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Completion {
    /// Whether it asks by itself as words are typed. A key asks either way.
    pub auto: bool,
    /// How long after the last key typed it asks, so a run of keys is one request.
    pub delay: Millis,
    /// The most rows the menu takes, its border included.
    pub max_height: u16,
    /// The most columns the menu takes, its border included.
    pub max_width: u16,
}

/// The least severe of what is shown, each taking in the ones worse than it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Error,
    Warning,
    Info,
    Hint,
    Off,
}

impl Level {
    #[must_use]
    pub fn shows(self, severity: Severity) -> bool {
        match self {
            Self::Error => severity == Severity::Error,
            Self::Warning => matches!(severity, Severity::Error | Severity::Warning),
            Self::Info => severity != Severity::Hint,
            Self::Hint => true,
            Self::Off => false,
        }
    }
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
