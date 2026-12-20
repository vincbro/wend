use std::fmt::{self, Display, Formatter};

/// Something a task can ask for that not every agent CLI can do. A driver says which it
/// supports, and is never asked for one it doesn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    /// Continue a session that an earlier run started.
    Resume,
    /// Think harder or less hard, as the user sets it.
    Effort,
    /// Extra instructions added to the agent's own.
    Instructions,
    /// A reply that fits a JSON schema.
    Schema,
    /// Read folders beside the one it works in.
    ExtraDirectories,
    /// Its text arrives as it is written, so it can be shown while the agent works. Without it
    /// the reply comes whole, at the end of each message.
    StreamedText,
}

impl Display for Feature {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Resume => "resume a session",
            Self::Effort => "take an effort level",
            Self::Instructions => "take extra instructions",
            Self::Schema => "answer in a schema",
            Self::ExtraDirectories => "read other folders",
            Self::StreamedText => "stream its text",
        })
    }
}
