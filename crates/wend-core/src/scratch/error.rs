use std::result;

use wend_text::text;

use crate::text_box;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    TextBox(#[from] text_box::Error),
    #[error(transparent)]
    Text(#[from] text::Error),
}

pub type Result<T> = result::Result<T, Error>;
