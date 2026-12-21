use std::result;

use crate::Feature;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("this agent can't {0}")]
    Unsupported(Feature),
    #[error("invalid store format: {0}")]
    StoreFormat(Box<str>),
}

pub type Result<T> = result::Result<T, Error>;
