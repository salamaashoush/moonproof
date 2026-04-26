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
//! [`finalize_unproven_transaction`] does both in one step using the
//! [`MoonproofProofProvider`] the host already constructed for the
//! contract-runtime path. The two pipelines share the same
//! [`moonproof_prover::EngineProvingProvider`] under the hood, so
//! contract-call key resolution (when a [`FileSystemZkConfigProvider`]
//! is attached) works identically.
//!
//! The output bytes are a tagged-serialized
//! `Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB>` —
//! ready for `pallet_midnight.send_mn_transaction`.
//!
//! [`MoonproofProofProvider`]: crate::runtime_builtin_providers::MoonproofProofProvider
//! [`FileSystemZkConfigProvider`]: crate::runtime_builtin_providers::FileSystemZkConfigProvider

use std::sync::Arc;

use crate::error::WalletError;
use crate::runtime_builtin_providers::MoonproofProofProvider;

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
/// Contract-call key resolution: identical to the runtime's
/// `prove_tx`. When `prover` was constructed via
/// `MoonproofProofProvider::with_zk_config(...)`, contract-circuit keys
/// are pre-loaded into the engine before proving.
#[uniffi::export(async_runtime = "tokio")]
pub async fn finalize_unproven_transaction(
    tx_bytes: Vec<u8>,
    prover: Arc<MoonproofProofProvider>,
) -> Result<Vec<u8>, WalletError> {
    prover
        .runtime()
        .prove_and_seal_tx(tx_bytes)
        .await
        .map_err(|e| WalletError::Serialization {
            details: format!("finalize_unproven_transaction: {e}"),
        })
}
