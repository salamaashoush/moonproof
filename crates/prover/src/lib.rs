//! Core proof generation library wrapping midnight-ledger's ZKIR v2 pipeline.
//!
//! Provides a high-level API for parsing Compact-compiled ZKIR circuits
//! and generating/verifying zk-SNARK proofs using the Midnight ZK stack.
//!
//! Key differences from the old midnight-zk approach:
//! - Uses `IrSource` (ZKIR v2) from midnight-ledger instead of `ZkirRelation` from midnight-zk
//! - Supports the full Compact instruction set (`constrain_bits`, `persistent_hash`, etc.)
//! - SRS files are managed by `MidnightDataProvider` (auto-download from S3)
//! - Proof generation uses `ProofPreimage` (matches the official proof-server protocol)

mod engine;
mod error;
mod provider;
mod resolver;
mod versioned;

pub use engine::{ProofResult, ProverEngine};
pub use error::ProverError;
pub use provider::EngineProvingProvider;
pub use resolver::BuiltinResolver;
pub use versioned::{ProofPreimageVersioned, ProofVersioned};

// Re-export key types that consumers need
pub use midnight_base_crypto::data_provider::MidnightDataProvider;
pub use midnight_serialize::{tagged_deserialize, tagged_serialize};
pub use midnight_transient_crypto::curve::Fr;
pub use midnight_transient_crypto::proofs::{
    KeyLocation, Proof, ProofPreimage, ProvingKeyMaterial, Resolver, WrappedIr,
};
pub use midnight_zkir::IrSource;
