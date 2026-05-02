use thiserror::Error;

#[derive(Debug, Error)]
pub enum SimulatorError {
    #[error("transaction malformed: {0}")]
    Malformed(String),

    #[error("transaction application failed: {0}")]
    Apply(String),

    #[error("block production failed: {0}")]
    BlockProduction(String),

    #[error("invalid simulator state: {0}")]
    InvalidState(String),

    #[error("genesis mint failed: {0}")]
    Genesis(String),
}

pub type Result<T> = std::result::Result<T, SimulatorError>;
