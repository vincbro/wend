use std::path::Path;

use crate::{Feature, McpServer};

/// What an agent is asked to do. What every agent CLI can be told is here, and `directories`,
/// `session`, `instructions`, `effort` and `schema` are asked for only where the driver's
/// [`Feature`]s say it can.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub prompt: Box<str>,
    /// The folder the agent works in, a worktree for a task that changes files.
    pub directory: Box<Path>,
    pub access: Access,
    /// The model to use, in the words of the CLI, or its own choice when none.
    pub model: Option<Box<str>>,
    pub session: Session,
    /// Instructions added to the agent's own, such as the standards of the project.
    pub instructions: Option<Box<str>>,
    pub effort: Option<Effort>,
    /// A JSON schema the reply has to fit, as text.
    pub schema: Option<Box<str>>,
    /// Folders it may read besides `directory`.
    pub directories: Box<[Box<Path>]>,
    /// Stdio MCP servers to expose to the agent session.
    pub mcp_servers: Box<[McpServer]>,
}

impl Task {
    /// A task that may only read, in a new session, with everything else left to the CLI.
    #[must_use]
    pub fn new(prompt: &str, directory: &Path) -> Self {
        Self {
            prompt: prompt.into(),
            directory: directory.into(),
            access: Access::ReadOnly,
            model: None,
            session: Session::New,
            instructions: None,
            effort: None,
            schema: None,
            directories: Box::default(),
            mcp_servers: Box::default(),
        }
    }

    /// What this task asks for that not every CLI can do.
    pub fn features(&self) -> impl Iterator<Item = Feature> {
        [
            matches!(self.session, Session::Resume(_)).then_some(Feature::Resume),
            self.effort.map(|_| Feature::Effort),
            self.instructions.as_ref().map(|_| Feature::Instructions),
            self.schema.as_ref().map(|_| Feature::Schema),
            (!self.directories.is_empty()).then_some(Feature::ExtraDirectories),
        ]
        .into_iter()
        .flatten()
    }
}

/// What an agent may do. A headless agent can't ask, so this is decided before it starts, and a
/// driver gives the CLI the least that allows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Read files and search them, and nothing else.
    ReadOnly,
    /// Also change files in its folder.
    Edit,
    /// Anything, running commands included. For a folder that is a sandbox of its own.
    Full,
}

/// A run starts a session or continues one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Session {
    New,
    /// Continue the session with this id, as an earlier run's `Event::Started` named it.
    Resume(Box<str>),
}

/// How hard the agent thinks, from the least to the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effort {
    Low,
    Medium,
    High,
    ExtraHigh,
    Max,
}
