//! Core proof generation library wrapping midnight-ledger's ZKIR pipeline.
//!
//! Provides a high-level API for parsing Compact-compiled ZKIR circuits
//! and generating/verifying zk-SNARK proofs using the Midnight ZK stack.
//!
//! Dispatches across **both ZKIR v2 (`midnight-zkir`) and ZKIR v3
//! (`midnight-zkir-v3`)**, mirroring the upstream
//! `midnight-ledger/proof-server/src/versioned_ir.rs` dispatch layer.
//! Compactc emits v2 by default; `--feature-zkir-v3` toggles to v3.
//! The prover sniffs the IR version (text or tagged-binary) and picks
//! the matching `Zkir` impl when calling `ProofPreimage::prove`.
//!
//! Key properties:
//! - Uses `IrSource` (v2/v3) from midnight-ledger instead of
//!   `ZkirRelation` from midnight-zk
//! - Supports the full Compact instruction set
//!   (`constrain_bits`, `persistent_hash`, etc.)
//! - SRS files are managed by `MidnightDataProvider` (auto-download
//!   from S3)
//! - Proof generation uses `ProofPreimage` (matches the official
//!   proof-server protocol)

mod engine;
mod error;
mod http_provider;
mod key_cache;
mod key_resolver;
mod offthread;
mod params_cache;
mod provider;
mod resolver;
mod versioned;
mod versioned_ir;

pub use engine::{params_dir, ProofResult, ProveTxInput, ProveTxOutput, ProverEngine, ProverStats};
pub use error::ProverError;
pub use http_provider::HttpProvingProvider;
pub use params_cache::CachingParamsProvider;
pub use provider::EngineProvingProvider;
pub use resolver::BuiltinResolver;
pub use versioned::{ProofPreimageVersioned, ProofVersioned};
pub use versioned_ir::{parse_zkir_json, parse_zkir_tagged, prove as prove_versioned, VersionedIr};

// Re-export key types that consumers need
pub use moonproof_ledger::base_crypto::data_provider::MidnightDataProvider;
pub use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
pub use moonproof_ledger::transient_crypto::curve::Fr;
pub use moonproof_ledger::transient_crypto::proofs::{
    KeyLocation, Proof, ProofPreimage, ProvingKeyMaterial, Resolver, WrappedIr,
};
// Both IR types — consumers picking a single version for typed work
// can import these directly; otherwise use `VersionedIr` and let the
// dispatcher decide.
pub use key_resolver::ContractKeyResolver;
pub use moonproof_ledger::zkir::IrSource as IrSourceV2;
#[cfg(not(feature = "ledger8"))]
pub use moonproof_ledger::zkir_v3::IrSource as IrSourceV3;
pub use offthread::prove_offthread;
