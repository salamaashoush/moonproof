//! Facade submission pipeline — proving-bridge fan-in, finalize bytes,
//! submit, and chain-parameters fetch.
//!
//! Mirrors `moonproof_wallet::facade::submission`. The `finalize_recipe`
//! step is the proving bridge's
//! [`crate::wallet::proving::finalize_unproven_transaction`] — same
//! input shape, same output shape, same `InProcessProofProvider` —
//! exposed there as the canonical "prove + seal" entry point so it's
//! reusable across shielded-only / dust-with-spends / facade flows.
//!
//! What lives here:
//!
//! - [`fetch_chain_parameters`] — pull `LedgerParameters` from an
//!   indexer's `block(None)` query and decode into a
//!   [`ChainParameters`] bundle.
//! - [`serialize_finalized_transaction`] — round-trip helper for the
//!   wire-format bytes [`finalize_unproven_transaction`] returns.
//! - [`submit_finalized`] — drive bytes through an FFI [`NodeClient`]
//!   and wait for the chosen [`SubmissionStage`].
//!
//! [`finalize_unproven_transaction`]: crate::wallet::proving::finalize_unproven_transaction
//! [`NodeClient`]: crate::node::NodeClient

use std::sync::Arc;

use moonproof_ledger::signatures::Signature;
use moonproof_ledger::ledger::structure::{ProofMarker, Transaction};
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize, Serializable, Tagged};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PureGeneratorPedersen;
use moonproof_indexer_client::{HttpIndexerClient, PublicDataProvider};
use moonproof_node_client::NodeClient as RustNodeClientTrait;

use crate::error::{NodeClientError, WalletError};
use crate::node::{NodeClient, SubmissionEvent, SubmissionStage};
use crate::wallet::midnight_keys::DustParameters;

type Db = InMemoryDB;
type FinalizedTransaction = Transaction<Signature, ProofMarker, PureGeneratorPedersen, Db>;

fn ser<T: Serializable + Tagged>(value: &T, context: &'static str) -> Result<Vec<u8>, WalletError> {
    let mut buf = Vec::with_capacity(4096);
    tagged_serialize(value, &mut buf).map_err(|e| WalletError::Serialization {
        details: format!("{context}: {e}"),
    })?;
    Ok(buf)
}

fn de<T: moonproof_ledger::serialize::Deserializable + Tagged>(
    bytes: &[u8],
    context: &'static str,
) -> Result<T, WalletError> {
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes)).map_err(|e| {
        WalletError::Serialization {
            details: format!("{context}: {e}"),
        }
    })
}

// =============================================================================
// ChainParameters — dust + cost-model bundle pulled from the indexer.
// =============================================================================

/// Chain parameters needed to build recipes that match the live chain.
///
/// `dust_parameters` is the per-network `DustParameters` Object the
/// dust sub-wallet was constructed with. `cost_model_bytes` is a
/// tagged-serialized
/// `moonproof_ledger::ledger::structure::TransactionCostModel` — moonproof's
/// orphan-rule pattern, since the ledger's cost model isn't directly
/// UniFFI-marshalable. `chain_time_secs` is the chain tip's block
/// timestamp in whole seconds since UNIX epoch.
#[derive(Clone, uniffi::Record)]
pub struct ChainParameters {
    pub dust_parameters: Arc<DustParameters>,
    pub cost_model_bytes: Vec<u8>,
    pub chain_time_secs: u64,
}

// =============================================================================
// FinalizedTransactionRecipe + SubmissionOptions.
// =============================================================================

/// Wire-format transaction recipe — the result of running the proving
/// bridge's `finalize_unproven_transaction` against an
/// [`crate::wallet::facade_transfer::UnprovenTransactionRecipe`].
#[derive(Clone, uniffi::Record)]
pub struct FinalizedTransactionRecipe {
    /// Tagged-serialized `Transaction<Signature, ProofMarker,
    /// PureGeneratorPedersen, InMemoryDB>` — the wire form
    /// `pallet_midnight.send_mn_transaction` accepts.
    pub transaction_bytes: Vec<u8>,
}

/// Options shaping a submission attempt.
#[derive(Clone, Copy, uniffi::Record)]
pub struct SubmissionOptions {
    /// Lifecycle stage to wait for. Defaults to `InBlock` via
    /// [`submission_options_default`] — matches the wallet crate's
    /// `SubmissionOptions::default()`.
    pub stage: SubmissionStage,
}

/// Default submission options — wait for `InBlock`. Mirrors
/// `moonproof_wallet::facade::submission::SubmissionOptions::default()`.
#[uniffi::export]
#[must_use]
pub fn submission_options_default() -> SubmissionOptions {
    SubmissionOptions {
        stage: SubmissionStage::InBlock,
    }
}

// =============================================================================
// serialize_finalized_transaction — round-trip helper.
// =============================================================================

/// Round-trip a [`FinalizedTransactionRecipe`] to bytes — useful as a
/// sanity check that the recipe parses cleanly into the wire shape
/// before submission.
#[uniffi::export]
pub fn serialize_finalized_transaction(
    recipe: FinalizedTransactionRecipe,
) -> Result<Vec<u8>, WalletError> {
    let tx: FinalizedTransaction = de(&recipe.transaction_bytes, "FinalizedTransactionRecipe")?;
    ser(&tx, "serialize_finalized_transaction")
}

// =============================================================================
// fetch_chain_parameters.
// =============================================================================

/// Fetch [`moonproof_ledger::ledger::structure::LedgerParameters`] from the
/// indexer's `block(None)` query and decode into the
/// moonproof-facing [`ChainParameters`] shape.
///
/// The indexer's `block.timestamp` is in milliseconds — we divide by
/// 1000 before returning.
#[uniffi::export(async_runtime = "tokio")]
pub async fn fetch_chain_parameters(indexer_url: String) -> Result<ChainParameters, WalletError> {
    let client = HttpIndexerClient::new(&indexer_url).map_err(|e| WalletError::Serialization {
        details: format!("fetch_chain_parameters: parse indexer url `{indexer_url}`: {e}"),
    })?;
    let block = client
        .block(None)
        .await
        .map_err(|e| WalletError::Serialization {
            details: format!("fetch_chain_parameters: indexer block(None): {e}"),
        })?
        .ok_or_else(|| WalletError::Serialization {
            details: "fetch_chain_parameters: indexer returned no block".to_owned(),
        })?;
    let bytes = hex::decode(&block.ledger_parameters).map_err(|e| WalletError::Serialization {
        details: format!("fetch_chain_parameters: ledger_parameters not valid hex: {e}"),
    })?;
    let params: moonproof_ledger::ledger::structure::LedgerParameters =
        de(bytes.as_slice(), "LedgerParameters")?;
    let chain_time_millis: i64 = block.timestamp;
    let chain_time_secs = u64::try_from(chain_time_millis.max(0) / 1000).unwrap_or(0);
    let cost_model_bytes = ser(&params.cost_model, "ChainParameters.cost_model")?;
    let dust_parameters = Arc::new(DustParameters { inner: params.dust });
    Ok(ChainParameters {
        dust_parameters,
        cost_model_bytes,
        chain_time_secs,
    })
}

// =============================================================================
// submit_finalized.
// =============================================================================

/// Submit `bytes` (the output of
/// [`crate::wallet::proving::finalize_unproven_transaction`]) through
/// `client` and wait for the first event at `options.stage`.
#[uniffi::export(async_runtime = "tokio")]
pub async fn submit_finalized(
    client: Arc<NodeClient>,
    bytes: Vec<u8>,
    options: SubmissionOptions,
) -> Result<SubmissionEvent, NodeClientError> {
    let event = client
        .inner()
        .send_and_wait_for(bytes, options.stage.into())
        .await
        .map_err(NodeClientError::from)?;
    Ok(event.into())
}
