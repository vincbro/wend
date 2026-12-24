use std::{error::Error as StdError, path::Path, result};

use wend_text::{buffer, text};
use wend_widgets::notifications::MessageKind;

use crate::{config, input, input::Failure, overlay, places::Places, scratch, syntax, text_box};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("buffer operation failed")]
    Buffer(#[from] buffer::Error),
    #[error(transparent)]
    Scratch(#[from] scratch::Error),
    #[error("text box operation failed")]
    TextBox(#[from] text_box::Error),
    #[error("text operation failed")]
    Text(#[from] text::Error),
    #[error("config is invalid")]
    Config(#[from] config::Error),
    /// What a command typed in the command line got wrong, which is all there is to say.
    #[error(transparent)]
    Command(input::Error),
    #[error("the file shown has no path to save to")]
    NoPath,
    #[error("unsaved changes")]
    Unsaved(Box<[Option<Box<Path>>]>),
    #[error("{} is already open as another document", .0.display())]
    PathOpen(Box<Path>),
    #[error(transparent)]
    Frontend(#[from] Failure),
    /// A language server could not be started, or ended.
    #[error("language server {name}: {reason}")]
    Server { name: Box<str>, reason: Box<str> },
    #[error("syntax failed")]
    Syntax(#[from] syntax::Error),
}

impl Error {
    /// Returns how bad the error is: a failure to find what a language says is no reason to
    /// treat the text as broken, so the editor says it as a warning.
    pub(super) fn kind(&self) -> MessageKind {
        match self {
            Self::Frontend(
                Failure::Language { .. } | Failure::Settings { .. } | Failure::Watch { .. },
            ) => MessageKind::Warning,
            Self::Buffer(_)
            | Self::Scratch(_)
            | Self::TextBox(_)
            | Self::Text(_)
            | Self::Config(_)
            | Self::Command(_)
            | Self::NoPath
            | Self::Unsaved(_)
            | Self::PathOpen(_)
            | Self::Frontend(
                Failure::Read { .. }
                | Failure::Write { .. }
                | Failure::Config { .. }
                | Failure::Search { .. }
                | Failure::Shell { .. }
                | Failure::Trust { .. },
            )
            | Self::Server { .. }
            | Self::Syntax(_) => MessageKind::Error,
        }
    }

    /// Returns what a message says: the error and what caused it, since an error alone often
    /// only says what was being done.
    ///
    /// The paths in it are shown the way `places` says, not as the error holds them.
    pub(super) fn describe(&self, places: &Places) -> String {
        let mut text = match self {
            Self::PathOpen(path) => {
                format!("{} is already open as another document", places.shown(path))
            }
            Self::Unsaved(files) => {
                let names: Vec<_> = files
                    .iter()
                    .map(|path| {
                        path.as_deref()
                            .map_or_else(|| "[scratch]".to_owned(), |path| places.shown(path))
                    })
                    .collect();
                format!("unsaved changes in {} (use :q! to quit)", names.join(", "))
            }
            Self::Frontend(Failure::Read { path, reason }) => {
                format!("failed to read {}: {reason}", places.shown(path))
            }
            Self::Frontend(Failure::Write { path, reason }) => {
                format!("failed to write {}: {reason}", places.shown(path))
            }
            other => other.to_string(),
        };
        let mut source = self.source();
        while let Some(cause) = source {
            text.push_str(": ");
            text.push_str(&cause.to_string());
            source = cause.source();
        }
        text
    }
}

pub type Result<T> = result::Result<T, Error>;

impl From<overlay::Error> for Error {
    fn from(error: overlay::Error) -> Self {
        match error {
            overlay::Error::TextBox(error) => Self::TextBox(error),
            overlay::Error::Config(error) => Self::Config(error),
            overlay::Error::Input(error) => Self::Command(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use toml_edit::de;
    use wend_term::frame::{Area, Rect};

    use super::*;
    use crate::{
        config::{Config, Target},
        text_box::TextBox,
    };

    #[test]
    fn a_message_for_a_config_the_text_box_refused_says_why() {
        let rect = Rect::new(0, 0, Area::new(20, 5));
        let mut config = Config::default();
        // A key that is a combo of its own and the start of a longer one
        config.keys.normal = de::from_str("g = \"quit\"\n\"g a\" = \"quit\"\n").unwrap();

        let error = TextBox::new(rect, &config, Target::TextBox).unwrap_err();
        let message = Error::from(error).describe(&Places::default());

        let reason = message
            .strip_prefix("text box operation failed: config is invalid: ")
            .unwrap_or_else(|| panic!("the chain of causes is told, got {message:?}"));
        assert!(!reason.is_empty(), "down to the reason, got {message:?}");
    }
}
