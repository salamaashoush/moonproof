//! Core proof generation library wrapping midnight-zk.
//!
//! Provides a high-level API for loading ZKIR circuits, setting up proving/verifying keys,
//! and generating/verifying zk-SNARK proofs using the Midnight ZK stack.

mod engine;
mod error;
mod srs;

pub use engine::{ProverEngine, ProofResult};
pub use error::ProverError;
pub use srs::SrsManager;

// Re-export key types that consumers need
pub use midnight_zkir::{IrType, IrValue, ZkirRelation};
pub use midnight_zk_stdlib::{MidnightVK, ZkStdLibArch};
pub use midnight_curves::Fq;
pub use midnight_proofs::poly::kzg::params::ParamsKZG;
