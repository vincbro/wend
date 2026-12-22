use std::result;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("file is not valid utf-8")]
    InvalidUtf8,
    #[error("file is too large, the limit is 4 GiB")]
    TooLarge,
}

pub type Result<T> = result::Result<T, Error>;
