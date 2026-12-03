//! What the frontend says of each language server it looks after.

use std::path::Path;

/// Which server: one is run for each name and root.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ServerKey {
    /// The name of the server in the config.
    pub name: Box<str>,
    /// The folder it is run in, which holds the files it is told of.
    pub root: Box<Path>,
}

/// Everything there is to say of a server at one time, which replaces what was said before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerState {
    /// Started and not ready to be told of files.
    Starting,
    Ready,
    /// Ready, and at work on something it tells of, such as indexing.
    Busy {
        task: Box<str>,
        /// At most 100, none when the server doesn't say how far it is.
        percent: Option<u8>,
    },
    /// Not run, since its root isn't trusted.
    Untrusted,
    /// Could not be started, or ended. It isn't started again.
    Failed {
        reason: Box<str>,
    },
}

impl ServerState {
    /// Whether there is a server that can say what is wrong with its files.
    #[must_use]
    pub fn is_running(&self) -> bool {
        match self {
            Self::Starting | Self::Ready | Self::Busy { .. } => true,
            Self::Untrusted | Self::Failed { .. } => false,
        }
    }
}
