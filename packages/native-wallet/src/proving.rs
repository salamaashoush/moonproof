//! Wallet proving bridge — single-step prove + seal for the wallet
//! sub-wallet path.
//!
//! Mirrors `crates/ffi-uniffi/src/wallet/proving.rs`. Takes a
//! pre-prove signed transaction (the shape `build_transfer_recipe` /
//! `build_init_swap_recipe` / `build_*registration_recipe` emit) and
//! returns the wire-format bytes the Midnight node accepts.
//!
//! Unlike the UniFFI surface — which threads a `MoonproofProofProvider`
//! Object through the call — this NAPI-RS variant takes the prover
//! configuration inline. The most common shape is "construct a fresh
//! `EngineProvingProvider` from `ProverEngine::from_env()` and an
//! optional `FileSystemZkConfigProvider` rooted at a directory of
//! contract artefacts." Hosts that need finer control over the
//! prover (e.g. pre-fetching SRS for specific circuit sizes) should
//! hold a separate `MoonproofProver` from `@moonproof/native-proof`
//! and reach for that crate's bridge instead — both share the same
//! underlying engine.

use midnight_base_crypto::signatures::Signature;
use midnight_ledger::structure::{ProofMarker, ProofPreimageMarker, Transaction};
use midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL;
use midnight_serialize::{tagged_deserialize, tagged_serialize, Tagged};
use midnight_storage::db::InMemoryDB;
use midnight_transient_crypto::commitment::{PedersenRandomness, PureGeneratorPedersen};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use napi::bindgen_prelude::*;
use napi_derive::napi;
use rand::rngs::OsRng;
use std::sync::Arc;

type Db = InMemoryDB;
type UnprovenTransaction = Transaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>;
type FinalizedTransaction = Transaction<Signature, ProofMarker, PureGeneratorPedersen, Db>;

fn ser<T: midnight_serialize::Serializable + Tagged>(
    value: &T,
    context: &'static str,
) -> Result<Buffer> {
    let mut buf = Vec::with_capacity(4096);
    tagged_serialize(value, &mut buf)
        .map_err(|e| Error::from_reason(format!("{context}: {e}")))?;
    Ok(Buffer::from(buf))
}

fn de<T: midnight_serialize::Deserializable + Tagged>(
    bytes: &[u8],
    context: &'static str,
) -> Result<T> {
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("{context}: {e}")))
}

/// Prove **and seal** a pre-prove transaction. Single-step replacement
/// for the wallet's `finalize_recipe` / `finalize_with_proving_provider`
/// — same input shape, same output shape, same `EngineProvingProvider`
/// the runtime crate uses.
///
/// `tx_bytes` is a tagged-serialized
/// `Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>`.
///
/// Returns the wire-format bytes:
/// `Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB>`.
///
/// Built-in ZSwap / Dust circuit key resolution is automatic. The
/// resulting `EngineProvingProvider` does NOT carry contract-circuit
/// keys — for transactions containing contract calls, use the
/// uniffi binding's `MoonproofProofProvider.with_zk_config(...)` flow
/// (which lives in `crates/ffi-uniffi`).
#[napi]
pub async fn finalize_unproven_transaction(tx_bytes: Buffer) -> Result<Buffer> {
    let bytes_vec = tx_bytes.to_vec();
    let bytes = bytes_vec.clone();
    tokio::task::spawn_blocking(move || -> Result<Buffer> {
        let unproven: UnprovenTransaction = de(&bytes_vec, "finalize_unproven_transaction.input")?;
        let engine = ProverEngine::from_env()
            .map_err(|e| Error::from_reason(format!("ProverEngine::from_env: {e}")))?;
        let prover = EngineProvingProvider::new(Arc::new(engine));

        let rt = tokio::runtime::Handle::current();
        let proven = rt
            .block_on(unproven.prove(prover, &INITIAL_COST_MODEL))
            .map_err(|e| Error::from_reason(format!("prove: {e:?}")))?;
        let sealed: FinalizedTransaction = proven.seal(OsRng);
        ser(&sealed, "finalize_unproven_transaction.output")
    })
    .await
    .map_err(|e| Error::from_reason(format!("finalize_unproven_transaction: {e}")))?
    .map(|b| {
        // touch the original to keep it from being dropped before the
        // closure runs — unused otherwise.
        let _ = bytes;
        b
    })
}
