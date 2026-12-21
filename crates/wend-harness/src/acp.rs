//! Agent Client Protocol (ACP) driver for `agy` and `opencode`.

mod probe;
mod protocol;
mod wire;

pub use probe::{AcpModelProbe, ProbeOutcome};
use protocol::AcpProtocol;

use crate::{Command, Driver, Feature, Protocol, Task};

/// An agent driven over the Agent Client Protocol (ACP) on stdio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Acp {
    pub name: Box<str>,
    pub program: Box<str>,
    pub arguments: Box<[Box<str>]>,
}

impl Acp {
    /// Creates an ACP driver for `program` with fixed `arguments`.
    #[must_use]
    pub fn new(name: &str, program: &str, arguments: &[&str]) -> Self {
        Self {
            name: name.into(),
            program: program.into(),
            arguments: arguments.iter().map(|&arg| Box::from(arg)).collect(),
        }
    }

    /// Creates an ACP driver from an owned config profile (`[runners.<name>]`).
    #[must_use]
    pub fn from_profile(name: &str, program: &str, arguments: &[Box<str>]) -> Self {
        Self {
            name: name.into(),
            program: program.into(),
            arguments: Box::from(arguments),
        }
    }

    /// Antigravity CLI (`agy acp --stdio`).
    #[must_use]
    pub fn agy() -> Self {
        Self::new("agy", "agy", &["acp", "--stdio"])
    }

    /// `opencode` (`opencode acp`).
    #[must_use]
    pub fn opencode() -> Self {
        Self::new("opencode", "opencode", &["acp"])
    }
}

impl Driver for Acp {
    fn name(&self) -> &str {
        &self.name
    }

    fn supports(&self, feature: Feature) -> bool {
        match feature {
            Feature::Resume | Feature::StreamedText => true,
            Feature::Effort
            | Feature::Instructions
            | Feature::Schema
            | Feature::ExtraDirectories => false,
        }
    }

    fn build(&self, task: &Task) -> Command {
        Command {
            program: self.program.clone(),
            arguments: self.arguments.clone(),
            directory: task.directory.clone(),
            environment: Box::default(),
        }
    }

    fn protocol(&self, task: &Task) -> Box<dyn Protocol> {
        Box::new(AcpProtocol::new(task))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{Access, Effort, Error, Session};

    #[test]
    fn agy_and_opencode_commands_use_their_acp_subcommands() {
        let task = Task::new("hi", Path::new("/work"));

        let agy = Acp::agy().command(&task).unwrap();
        assert_eq!(&*agy.program, "agy");
        assert_eq!(agy.arguments.as_ref(), ["acp".into(), "--stdio".into()]);
        assert_eq!(&*agy.directory, Path::new("/work"));

        let mut full = task.clone();
        full.access = Access::Full;
        let agy_full = Acp::agy().command(&full).unwrap();
        assert_eq!(
            agy_full.arguments.as_ref(),
            ["acp".into(), "--stdio".into()]
        );

        let opencode = Acp::opencode().command(&task).unwrap();
        assert_eq!(&*opencode.program, "opencode");
        assert_eq!(opencode.arguments.as_ref(), ["acp".into()]);
    }

    #[test]
    fn resume_is_supported_and_unsupported_features_are_refused() {
        let mut resume = Task::new("hi", Path::new("/work"));
        resume.session = Session::Resume("s1".into());
        assert!(Acp::agy().command(&resume).is_ok());

        let mut effort = Task::new("hi", Path::new("/work"));
        effort.effort = Some(Effort::High);
        assert_eq!(
            Acp::agy().command(&effort).unwrap_err(),
            Error::Unsupported(Feature::Effort)
        );
    }
}
