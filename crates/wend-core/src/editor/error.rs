use std::{error::Error as StdError, path::Path, result};

use super::MessageKind;
use crate::{
    buffer, config,
    input::{self, Failure},
    places::Places,
    syntax, text_box,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("buffer operation failed")]
    Buffer(#[from] buffer::Error),
    #[error("text box operation failed")]
    TextBox(#[from] text_box::Error),
    #[error("config is invalid")]
    Config(#[from] config::Error),
    /// What a command typed in the command line got wrong, which is all there is to say.
    #[error(transparent)]
    Command(input::Error),
    #[error("the file shown has no path to save to")]
    NoPath,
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
            Self::Frontend(Failure::Language { .. } | Failure::Settings { .. }) => {
                MessageKind::Warning
            }
            _ => MessageKind::Error,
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
