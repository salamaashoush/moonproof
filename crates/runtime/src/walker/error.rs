//! Walker decode errors.

use thiserror::Error;

#[derive(Debug, Error)]
#[error("walker: {0}")]
pub struct DecodeError(pub String);

impl DecodeError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

pub type DecodeResult<T> = std::result::Result<T, DecodeError>;
