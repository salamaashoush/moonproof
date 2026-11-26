//! Wallet proving bridge — single-step prove + seal for the wallet
//! sub-wallet path.
//!
//! Mirrors `crates/sdk-ffi/src/wallet/proving.rs`. Takes a
//! pre-prove signed transaction (the shape `build_transfer_recipe` /
//! `build_init_swap_recipe` / `build_*registration_recipe` emit) and
//! returns the wire-format bytes the Midnight node accepts.

use moonproof_ledger::ledger::structure::{ProofMarker, ProofPreimageMarker, Transaction};
use moonproof_ledger::onchain_runtime::cost_model::INITIAL_COST_MODEL;
use moonproof_ledger::serialize::{Tagged, tagged_deserialize, tagged_serialize};
use moonproof_ledger::signatures::Signature;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::{PedersenRandomness, PureGeneratorPedersen};
use moonproof_macros::js_export;
use moonproof_prover::HttpProvingProvider;
use rand::rngs::OsRng;

use crate::js::{JsBytes, Result, err};

type Db = InMemoryDB;
type UnprovenTransaction = Transaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>;
type FinalizedTransaction = Transaction<Signature, ProofMarker, PureGeneratorPedersen, Db>;

fn ser<T: moonproof_ledger::serialize::Serializable + Tagged>(
    value: &T,
    context: &'static str,
) -> Result<JsBytes> {
    let mut buf = Vec::with_capacity(4096);
    tagged_serialize(value, &mut buf).map_err(|e| err(format!("{context}: {e}")))?;
    Ok(JsBytes::from(buf))
}

fn de<T: moonproof_ledger::serialize::Deserializable + Tagged>(
    bytes: &[u8],
    context: &'static str,
) -> Result<T> {
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes))
        .map_err(|e| err(format!("{context}: {e}")))
}

/// Prove **and seal** a pre-prove transaction. Single-step replacement
/// for the wallet's `finalize_recipe` / `finalize_with_proving_provider`
/// — same input shape, same output shape, same proving providers the
/// runtime crate uses.
///
/// `tx_bytes` is a tagged-serialized
/// `Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>`.
///
/// When `proof_server_url` is set, proofs are requested from that HTTP
/// proof server (required in browsers; works on Node/Bun too). When
/// omitted on Node/Bun, proves in process via `ProverEngine::from_env()`.
#[js_export]
pub async fn finalize_unproven_transaction(
    tx_bytes: JsBytes,
    proof_server_url: Option<String>,
) -> Result<JsBytes> {
    let bytes = tx_bytes.to_vec();
    let unproven: UnprovenTransaction = de(&bytes, "finalize_unproven_transaction.input")?;

    let proven = match proof_server_url {
        Some(base_url) => {
            let provider = HttpProvingProvider::new(base_url);
            #[cfg(target_arch = "wasm32")]
            {
                unproven
                    .prove(provider, &INITIAL_COST_MODEL)
                    .await
                    .map_err(|e| err(format!("prove: {e:?}")))?
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                moonproof_prover::prove_offthread(move || async move {
                    unproven.prove(provider, &INITIAL_COST_MODEL).await
                })
                .await
                .map_err(|e| err(format!("prove: {e}")))?
                .map_err(|e| err(format!("prove: {e:?}")))?
            }
        }
        None => {
            #[cfg(target_arch = "wasm32")]
            {
                return Err(err(
                    "finalizeUnprovenTransaction requires proofServerUrl in a browser",
                ));
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                use moonproof_prover::{EngineProvingProvider, ProverEngine};
                let engine = ProverEngine::from_env()
                    .map_err(|e| err(format!("ProverEngine::from_env: {e}")))?;
                let provider = EngineProvingProvider::new(std::sync::Arc::new(engine));
                moonproof_prover::prove_offthread(move || async move {
                    unproven.prove(provider, &INITIAL_COST_MODEL).await
                })
                .await
                .map_err(|e| err(format!("prove: {e}")))?
                .map_err(|e| err(format!("prove: {e:?}")))?
            }
        }
    };

    let sealed: FinalizedTransaction = proven.seal(OsRng);
    ser(&sealed, "finalize_unproven_transaction.output")
}
