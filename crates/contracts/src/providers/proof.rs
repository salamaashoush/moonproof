//! Proof provider trait — port of
//! `@midnight-ntwrk/midnight-js-types/src/proof-provider.ts`.
//!
//! Wraps an HTTP proof server (or an in-process prover) that upgrades
//! a `Transaction<Signature, ProofPreimageMarker, PedersenRandomness>`
//! into `Transaction<Signature, ProofMarker, PedersenRandomness>` —
//! i.e. computes the ZK proofs for every contract-call segment and
//! every zswap input/output.
//!
//! The `cost_model` input from TS `createProofProvider(provingProvider,
//! costModel)` is an implementation detail of the concrete impl;
//! callers only see `prove_tx`.

use moonproof_macros::async_trait;

use crate::error::Result;
use crate::tx_phase::{ProvenTx, UnprovenTx};

/// Configuration for a single proof request. Port of TS
/// `ProveTxConfig`.
#[derive(Debug, Clone, Default)]
pub struct ProveTxConfig {
    /// Timeout in milliseconds. `None` = use the implementation's
    /// default (typically "no timeout").
    pub timeout_ms: Option<u64>,
}

/// Rust port of TS `ProofProvider`.
#[async_trait]
pub trait ProofProvider: Send + Sync + std::fmt::Debug {
    /// Create call proofs for the given unproven transaction.
    ///
    /// Input: an [`UnprovenTx`] — the "pre-prove" shape.
    /// Output: a [`ProvenTx`] — the "post-prove, pre-bind" shape the
    /// wallet provider balances.
    async fn prove_tx(&self, tx: UnprovenTx, config: &ProveTxConfig) -> Result<ProvenTx>;
}

#[async_trait]
impl<T: ProofProvider + ?Sized> ProofProvider for std::sync::Arc<T> {
    async fn prove_tx(&self, tx: UnprovenTx, config: &ProveTxConfig) -> Result<ProvenTx> {
        (**self).prove_tx(tx, config).await
    }
}

#[async_trait]
impl<T: ProofProvider + ?Sized> ProofProvider for Box<T> {
    async fn prove_tx(&self, tx: UnprovenTx, config: &ProveTxConfig) -> Result<ProvenTx> {
        (**self).prove_tx(tx, config).await
    }
}
