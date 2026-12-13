use std::collections::BTreeMap;

use serde::Deserialize;

use super::{Error, Result};

/// A value of a server's `options` or `settings`, which the config writes in TOML and the
/// frontend sends as JSON. The core only carries it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Boolean(bool),
    Integer(i64),
    Float(f64),
    String(Box<str>),
    Array(Box<[Self]>),
    Table(BTreeMap<Box<str>, Self>),
}

/// How to run a language server, which the frontend does: the core only carries what the config
/// says.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    /// The program, found in the `PATH` unless it has a slash.
    pub command: Box<str>,
    #[serde(default)]
    pub args: Box<[Box<str>]>,
    /// The names of the files that mark the root of a project. The topmost folder above a file
    /// that has one is the root, so a server of a workspace is started once for all its members.
    #[serde(default)]
    pub roots: Box<[Box<str>]>,
    /// What the server is sent when it starts, as its `initializationOptions`.
    pub options: Option<Value>,
    /// What the server is told when it asks for its configuration.
    pub settings: Option<Value>,
}

/// The `[servers]` tables of the config, by the name a language lists them under.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(try_from = "BTreeMap<Box<str>, Server>")]
pub struct Servers(BTreeMap<Box<str>, Server>);

impl TryFrom<BTreeMap<Box<str>, Server>> for Servers {
    type Error = Error;

    fn try_from(servers: BTreeMap<Box<str>, Server>) -> Result<Self> {
        if servers.contains_key("") {
            return Err(Error::EmptyServerName);
        }
        Ok(Self(servers))
    }
}

impl Servers {
    /// The server called `name`, if the config has one.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Server> {
        self.0.get(name)
    }

    /// The servers by name, in the order of their names.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Server)> {
        self.0.iter().map(|(name, server)| (&**name, server))
    }
}

#[cfg(test)]
mod tests {
    use toml_edit::de;

    use super::*;

    fn parsed(text: &str) -> Result<Servers> {
        Ok(de::from_str(text)?)
    }

    #[test]
    fn a_server_says_how_to_run_it_and_what_it_is_told() {
        let servers = parsed(
            r#"
            [analyzer]
            command = "rust-analyzer"
            args = ["--log-file", "x"]
            roots = ["Cargo.toml"]
            options = { cargo = { features = "all" } }
            settings = { check = { command = "clippy" }, depth = 3, on = true, ratio = 1.5 }
            "#,
        )
        .unwrap();
        let server = servers.get("analyzer").unwrap();

        assert_eq!(&*server.command, "rust-analyzer");
        assert_eq!(server.args.len(), 2);
        assert_eq!(&*server.roots, ["Cargo.toml".into()]);
        let Some(Value::Table(settings)) = &server.settings else {
            panic!("the settings are a table");
        };
        assert_eq!(settings["depth"], Value::Integer(3));
        assert_eq!(settings["on"], Value::Boolean(true));
        assert_eq!(settings["ratio"], Value::Float(1.5));
        assert!(
            matches!(&settings["check"], Value::Table(check) if check["command"] == Value::String("clippy".into())),
            "a table in a table stays one"
        );
    }

    #[test]
    fn what_a_server_leaves_out_is_empty() {
        let servers = parsed("[a]\ncommand = \"a\"").unwrap();
        let server = servers.get("a").unwrap();

        assert!(server.args.is_empty() && server.roots.is_empty());
        assert!(server.options.is_none() && server.settings.is_none());
    }

    #[test]
    fn a_server_with_no_command_or_an_unknown_setting_is_an_error() {
        assert!(parsed("[a]\nargs = []").is_err(), "no command to run");
        assert!(
            parsed("[a]\ncommand = \"a\"\nroot = [\"x\"]").is_err(),
            "a typo is said and not ignored"
        );
    }

    #[test]
    fn an_empty_server_name_is_rejected() {
        assert!(
            parsed("[\"\"]\ncommand = \"a\"").is_err(),
            "a server must have a non-empty name"
        );
    }
}
