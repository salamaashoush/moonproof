//! Unified error type for the `moonproof-dapp` Rust consumer SDK.

/// Error returned by high-level [`crate::Client`], [`crate::ContractHandle`],
/// [`crate::crypto`], [`crate::tx`], and [`crate::keystore`] operations.
#[derive(Debug, thiserror::Error)]
pub enum SdkError {
    /// Configuration or input validation failed.
    #[error("configuration error: {0}")]
    Config(String),

    /// A circuit assertion failed and the transaction reverted.
    #[error("contract reverted: {0}")]
    Reverted(String),

    /// Invalid caller input (malformed hex, out-of-range Merkle depth/index, etc.).
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Transaction serialization, balancing, or inspection error.
    #[error("transaction error: {0}")]
    Tx(String),

    /// Operation is unsupported on the active backend (for example, relaying a
    /// live proven transaction against the in-process simulator).
    #[error("unsupported on {backend}: {operation}")]
    Unsupported {
        backend: &'static str,
        operation: &'static str,
    },

    /// Underlying chain, prover, indexer, or runtime failure.
    #[error("chain error: {0}")]
    Chain(String),
}

/// Result alias using [`SdkError`].
pub type SdkResult<T> = Result<T, SdkError>;

impl From<moonproof_testkit::Error> for SdkError {
    fn from(err: moonproof_testkit::Error) -> Self {
        match err {
            moonproof_testkit::Error::Reverted { reason, .. } => Self::Reverted(reason),
            moonproof_testkit::Error::Config(msg) => Self::Config(msg),
            other => Self::Chain(other.to_string()),
        }
    }
}

impl From<moonproof_contracts::ContractRuntimeError> for SdkError {
    fn from(err: moonproof_contracts::ContractRuntimeError) -> Self {
        match err {
            moonproof_contracts::ContractRuntimeError::AssertionFailed(reason) => {
                Self::Reverted(reason)
            }
            other => Self::Chain(other.to_string()),
        }
    }
}
