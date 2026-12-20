use std::result;

use crate::Feature;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("this agent can't {0}")]
    Unsupported(Feature),
}

pub type Result<T> = result::Result<T, Error>;
