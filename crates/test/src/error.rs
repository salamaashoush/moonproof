//! Error type surfaced by the test harness.

use thiserror::Error;

/// Errors the test harness raises.
#[derive(Debug, Error)]
pub enum TestError {
    #[error("sandbox setup: {0}")]
    SandboxSetup(String),

    #[error("wallet sync: {0}")]
    WalletSync(String),

    #[error("verifier-key load for `{contract}::{circuit}`: {source}")]
    VerifierKeyLoad {
        contract: &'static str,
        circuit: String,
        #[source]
        source: anyhow::Error,
    },

    #[error("deploy `{contract}`: {source}")]
    Deploy {
        contract: &'static str,
        #[source]
        source: anyhow::Error,
    },

    #[error("call `{contract}::{circuit}`: {source}")]
    Call {
        contract: &'static str,
        circuit: String,
        #[source]
        source: anyhow::Error,
    },

    #[error("read state at {address}: {source}")]
    ReadState {
        address: String,
        #[source]
        source: anyhow::Error,
    },

    #[error("expected revert matching {matcher} but call succeeded")]
    UnexpectedSuccess { matcher: String },

    #[error("expected revert matching {matcher} but error was: {actual}")]
    RevertMismatch { matcher: String, actual: String },

    #[error("contract IR build for `{contract}`: {source}")]
    BuildExecutable {
        contract: &'static str,
        #[source]
        source: anyhow::Error,
    },
}

pub type Result<T, E = TestError> = ::std::result::Result<T, E>;
