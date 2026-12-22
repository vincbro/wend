use std::result;

use crate::{text, text_box};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    TextBox(#[from] text_box::Error),
    #[error(transparent)]
    Text(#[from] text::Error),
}

pub type Result<T> = result::Result<T, Error>;
