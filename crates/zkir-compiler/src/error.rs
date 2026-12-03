//! Error types for the direct `RuntimeIr` to ZKIR v3.2 compiler.

use thiserror::Error;

/// Errors returned while lowering `RuntimeIr` to ZKIR v3.2 or emitting contract artifacts.
#[derive(Debug, Error)]
pub enum CompileError {
    /// Requested circuit does not exist in `RuntimeIr::circuits`.
    #[error("circuit `{0}` not found in RuntimeIr")]
    CircuitNotFound(String),

    /// Cyclic call graph detected while inlining internal helper circuits.
    #[error("cyclic circuit call detected: `{0}`")]
    CyclicCall(String),

    /// Circuit exceeds Midnight's on-chain call public-input limit.
    #[error("circuit `{circuit}` emits {count} public inputs, exceeding limit {limit}")]
    TooManyPublicInputs {
        circuit: String,
        count: usize,
        limit: usize,
    },

    /// Reference to an unbound variable name.
    #[error("unbound variable `{0}`")]
    UnboundVariable(String),

    /// Type mismatch or invalid layout encountered during lowering.
    #[error("type error: {0}")]
    TypeError(String),

    /// Unsupported IR construct or intrinsic.
    #[error("unsupported IR construct: {0}")]
    Unsupported(String),

    /// Invalid IR structure (malformed literal, invalid VM op, etc.).
    #[error("invalid IR: {0}")]
    InvalidIr(String),

    /// ZKIR JSON serialization or `IrSource` deserialization failure.
    #[error("ZKIR codec error: {0}")]
    ZkirCodec(String),

    /// Binary serialization failure (`.bzkir`, prover/verifier keys).
    #[error("serialization error: {0}")]
    Serialize(String),

    /// Key generation failure.
    #[error("keygen error: {0}")]
    Keygen(String),

    /// Filesystem I/O failure when writing artifacts.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
