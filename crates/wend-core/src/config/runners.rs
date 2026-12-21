use std::{collections::BTreeMap, result};

use serde::{Deserialize, Deserializer};

use super::{Error, Result};

/// One configured ACP agent runner profile (`[runners.<name>]`) with three model tiers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runner {
    /// The program, found in `PATH` unless it has a slash.
    pub command: Box<str>,
    #[serde(default)]
    pub args: Box<[Box<str>]>,
    /// Model used for Orchestra sessions (Ask, Ideas, Circle Back). `None` leaves the CLI default.
    #[serde(default, deserialize_with = "deserialize_non_empty")]
    pub orchestra_model: Option<Box<str>>,
    /// Model used for Task worker sessions. `None` leaves the CLI default.
    #[serde(default, deserialize_with = "deserialize_non_empty")]
    pub task_model: Option<Box<str>>,
    /// Model recommended for subagents spawned inside a task session. `None` leaves the CLI default.
    #[serde(default, deserialize_with = "deserialize_non_empty")]
    pub worker_model: Option<Box<str>>,
}

impl Runner {
    #[must_use]
    pub fn orchestra_model(&self) -> Option<&str> {
        self.orchestra_model.as_deref()
    }

    #[must_use]
    pub fn task_model(&self) -> Option<&str> {
        self.task_model.as_deref()
    }

    #[must_use]
    pub fn worker_model(&self) -> Option<&str> {
        self.worker_model.as_deref()
    }
}

pub(super) fn deserialize_non_empty<'de, D>(
    deserializer: D,
) -> result::Result<Option<Box<str>>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value
        .as_deref()
        .map(str::trim)
        .filter(|trimmed| !trimmed.is_empty())
        .map(Box::from))
}

/// The `[runners]` tables of the config, by profile name (for example `agy`, `opencode`,
/// `opencode-work`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "BTreeMap<Box<str>, Runner>")]
pub struct Runners(BTreeMap<Box<str>, Runner>);

impl TryFrom<BTreeMap<Box<str>, Runner>> for Runners {
    type Error = Error;

    fn try_from(runners: BTreeMap<Box<str>, Runner>) -> Result<Self> {
        if runners.contains_key("") {
            return Err(Error::EmptyRunnerName);
        }
        Ok(Self(runners))
    }
}

impl Runners {
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Runner> {
        self.0.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Runner)> {
        self.0.iter().map(|(name, runner)| (&**name, runner))
    }
}

#[cfg(test)]
mod tests {
    use crate::config::Config;

    #[test]
    fn a_runner_profile_can_inherit_command_and_override_model_tiers() {
        let config = Config::parse(
            r#"
            [runners.opencode-work]
            inherits = "opencode"
            orchestra_model = "bedrock/opus"
            task_model = "bedrock/sonnet"
            worker_model = "bedrock/haiku"
            "#,
        )
        .unwrap();

        let work = config.runners.get("opencode-work").unwrap();
        assert_eq!(&*work.command, "opencode");
        assert_eq!(work.args.as_ref(), ["acp".into()]);
        assert_eq!(work.orchestra_model(), Some("bedrock/opus"));
        assert_eq!(work.task_model(), Some("bedrock/sonnet"));
        assert_eq!(work.worker_model(), Some("bedrock/haiku"));
    }
}
