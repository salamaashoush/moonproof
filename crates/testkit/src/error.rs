use std::path::PathBuf;

/// Why an environment operation failed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("no contract named `{name}` in this project (declared: {declared})")]
    UnknownContract { name: String, declared: String },
    #[error("contract artifact not found at {}: run `moonproof build` first", .0.display())]
    MissingArtifact(PathBuf),
    #[error("loading contract `{name}`: {message}")]
    Load { name: String, message: String },
    #[error("account `{name}`: {message}")]
    Account { name: String, message: String },
    #[error("`{contract}` has no circuit `{circuit}` (circuits: {available})")]
    UnknownCircuit {
        contract: String,
        circuit: String,
        available: String,
    },
    #[error("`{contract}` has no ledger field `{field}` (fields: {available})")]
    UnknownField {
        contract: String,
        field: String,
        available: String,
    },
    #[error("deploying `{contract}`: {message}")]
    Deploy { contract: String, message: String },
    #[error("verifying `{contract}`: {message}")]
    Verify { contract: String, message: String },
    #[error("maintaining `{contract}`: {message}")]
    Maintenance { contract: String, message: String },
    #[error("joining `{contract}` at {address}: {message}")]
    Join {
        contract: String,
        address: String,
        message: String,
    },
    /// A circuit's `assert` did not hold; the chain is unchanged.
    #[error("{contract}.{circuit} reverted: {reason}")]
    Reverted {
        contract: String,
        circuit: String,
        reason: String,
    },
    /// A circuit's execution failed, or the ledger would reject what it
    /// did (an overspend); the chain is unchanged.
    #[error("{contract}.{circuit} failed: {message}")]
    Call {
        contract: String,
        circuit: String,
        message: String,
    },
    #[error("reading `{contract}.{field}`: {message}")]
    Ledger {
        contract: String,
        field: String,
        message: String,
    },
    #[error("no contract {0} on this chain")]
    UnknownContractId(String),
    #[error("no batch {0} is open on this chain")]
    UnknownBatch(u64),
    #[error("committing the batch: {0}")]
    Batch(String),
    #[error("no snapshot {0} on this chain")]
    UnknownSnapshot(u64),
    /// The chain cannot do this: a network has no clock to move, no
    /// snapshots and no funding faucet of its own.
    #[error("{operation} is only available on the simulator; this chain is {chain}")]
    Unsupported {
        operation: &'static str,
        chain: String,
    },
    #[error("configuration: {0}")]
    Config(String),
    #[error("network {network}: {message}")]
    Network { network: String, message: String },
}

pub type Result<T> = std::result::Result<T, Error>;
