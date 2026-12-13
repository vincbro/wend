use std::result;

use crate::text_box;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    TextBox(#[from] text_box::Error),
}

pub type Result<T> = result::Result<T, Error>;
