//! Wallet proving bridge — turns a pre-prove signed transaction into
//! the wire-format bytes the Midnight node accepts.
//!
//! The wallet's facade / dust-spend / shielded-only pipelines all
//! produce a tagged-serialized
//! `Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>`
//! (signed but pre-prove, pre-bind). To submit it, the caller needs to:
//!
//! 1. Run every preimage through a real prover.
//! 2. Seal the binding commitment.
//!
//! [`finalize_unproven_transaction`] does both in one step. The host
//! supplies the in-process [`crate::prover::Prover`] engine — same
//! one passed to [`crate::runtime_providers::ProofProvider::in_process`]
//! for the contract pipeline, so contract-call key resolution stays
//! identical.
//!
//! The output bytes are a tagged-serialized
//! `Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB>` —
//! ready for `pallet_midnight.send_mn_transaction`.

use std::sync::Arc;

use moonproof_contracts::providers::in_process_proof::InProcessProofProvider;

use crate::error::WalletError;
use crate::prover::Prover;
use crate::runtime_providers::ZkConfigProvider;

/// Prove **and seal** a pre-prove transaction. Single-step replacement
/// for the wallet's `finalize_recipe` / `finalize_with_proving_provider`
/// helpers when called through the FFI.
///
/// `tx_bytes` is a tagged-serialized
/// `Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>`
/// — the shape `build_shielded_transaction`,
/// `build_dust_transaction`, `build_transaction` (unshielded), and the
/// facade's `build_transfer_recipe` / `build_init_swap_recipe` /
/// `build_registration_recipe` all emit.
///
/// Returns the wire-format bytes:
/// `Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB>`.
///
/// Optional `zk_config`: contract-call key resolution. Required when
/// the unproven tx contains contract-call segments; `None` is fine for
/// pure dust / zswap / unshielded flows.
#[uniffi::export(async_runtime = "tokio")]
pub async fn finalize_unproven_transaction(
    tx_bytes: Vec<u8>,
    prover: Arc<Prover>,
    zk_config: Option<Arc<ZkConfigProvider>>,
) -> Result<Vec<u8>, WalletError> {
    let engine = moonproof_prover::EngineProvingProvider::new(prover.engine());
    let mut runtime_proof = InProcessProofProvider::new(engine);
    if let Some(zk) = zk_config {
        runtime_proof = runtime_proof.with_zk_config(zk.inner.clone());
    }
    runtime_proof
        .prove_and_seal_tx(tx_bytes)
        .await
        .map_err(|e| WalletError::Serialization {
            details: format!("finalize_unproven_transaction: {e}"),
        })
}
