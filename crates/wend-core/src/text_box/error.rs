use std::result;

use wend_text::text;

use crate::config;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    // Boxed since a config error is large and the text one next to it is not. It is the source,
    // so a message that walks the sources says what made the config invalid.
    #[error("config is invalid")]
    Config(#[source] Box<config::Error>),
    #[error("text operation failed")]
    Text(#[from] text::Error),
}

impl From<config::Error> for Error {
    fn from(error: config::Error) -> Self {
        Self::Config(Box::new(error))
    }
}

pub type Result<T> = result::Result<T, Error>;
