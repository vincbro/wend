use serde::{Deserialize, Deserializer};

/// A setting that is a value, or a command that works the value out.
///
/// In a config file it is the value itself (`max_width = 100`) or a table that holds the
/// command (`max_width = { command = "rustfmt …" }`), so what a string means never depends on the
/// setting. The core only carries a command, it never runs one: the frontend resolves it, and
/// what comes out is a plain `T`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolvable<T> {
    /// The value, as the file says it.
    Fixed(T),
    /// A command that prints the value, which the frontend runs.
    Command(Box<str>),
}

/// What a file writes for a command.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandTable {
    command: Box<str>,
}

/// What a file writes, which is the value or the table of a command.
#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "expected the value, or a table like { command = \"…\" } that prints it"
)]
enum Written<T> {
    Command(CommandTable),
    Fixed(T),
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Resolvable<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Written::deserialize(deserializer)? {
            Written::Command(CommandTable { command }) => Self::Command(command),
            Written::Fixed(value) => Self::Fixed(value),
        })
    }
}

#[cfg(test)]
mod tests {
    use toml_edit::de;

    use super::*;

    #[derive(Debug, Deserialize)]
    struct Holder {
        width: Resolvable<u64>,
        name: Option<Resolvable<Box<str>>>,
    }

    fn parsed(text: &str) -> Result<Holder, de::Error> {
        de::from_str(text)
    }

    #[test]
    fn a_value_is_written_as_itself() {
        let holder = parsed("width = 100\nname = \"rust\"\n").unwrap();

        assert_eq!(holder.width, Resolvable::Fixed(100));
        assert_eq!(holder.name, Some(Resolvable::Fixed("rust".into())));
    }

    #[test]
    fn a_command_is_a_table_so_a_string_is_never_one() {
        let holder =
            parsed("width = { command = \"echo 80\" }\nname = { command = \"echo x\" }\n").unwrap();

        assert_eq!(holder.width, Resolvable::Command("echo 80".into()));
        assert_eq!(
            holder.name,
            Some(Resolvable::Command("echo x".into())),
            "a string setting can be a command too, which a bare string could not say"
        );
    }

    #[test]
    fn a_setting_that_is_missing_is_said_by_its_name() {
        let error = parsed("name = \"x\"\n").unwrap_err().to_string();

        assert!(error.contains("missing field `width`"), "{error}");
    }

    #[test]
    fn what_is_neither_is_an_error_that_says_how_to_write_it() {
        for text in [
            "width = \"wide\"\n",
            "width = { cmd = \"x\" }\n",
            "width = { command = \"x\", extra = 1 }\n",
        ] {
            let error = parsed(text).unwrap_err().to_string();
            assert!(error.contains("{ command ="), "{text}: {error}");
        }
    }
}
