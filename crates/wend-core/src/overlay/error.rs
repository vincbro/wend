use std::result;

use crate::{config, input, text_box};

#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error(transparent)]
    TextBox(#[from] text_box::Error),
    #[error(transparent)]
    Config(#[from] config::Error),
    #[error(transparent)]
    Input(#[from] input::Error),
}

pub(crate) type Result<T> = result::Result<T, Error>;
