//! Sign + prove + finalize + submit a wallet recipe.
//!
//! Returns the bytes alongside the submission event so hosts that want
//! to record the transaction (CLI's pending-tx + tx-history disk
//! stores) can do so without recomputing the on-chain payload.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use anyhow::{anyhow, Context, Result};
use midnight_base_crypto::time::{Duration as MidnightDuration, Timestamp};
use moonproof_node_client::{SubmissionEvent, SubmissionStage};
use moonproof_prover::{EngineProvingProvider, ProverEngine};

use crate::facade::{
    finalize_recipe as finalize_facade_recipe, serialize_finalized, sign_recipe, submit_finalized,
};
use crate::{SubmissionOptions, TokenType, UnprovenTransactionRecipe, WalletError};

use super::connect::WalletSession;
use super::sync::{sync_wallet_fresh, SyncedWallet, INDEXER_SYNC_TIMEOUT};

/// Default TTL added to every wallet-built transaction. Matches the
/// upstream local-dev funding script's 30-minute window plus the
/// integration tests' 1-hour window — pick the longer of the two so
/// users on slow harnesses don't hit a TTL-expired rejection.
pub const TRANSACTION_TTL_SECS: u64 = 3600;

/// Compute the TTL stamped on every wallet-built transaction —
/// `block_ts + TRANSACTION_TTL_SECS`. Single helper so all four
/// recipe-builder call sites (balance, transfer, register-dust,
/// faucet) agree on the window.
#[must_use]
pub fn ttl_from(block_ts: Timestamp) -> Timestamp {
    block_ts + MidnightDuration::from_secs(i128::from(TRANSACTION_TTL_SECS))
}

/// Build the proving provider used to finalize wallet recipes. Local
/// in-process proving via `MidnightDataProvider`'s on-demand SRS
/// fetch — mirrors the `mint_deploy` example and the genesis
/// submission integration test.
pub fn build_engine_provider() -> Result<EngineProvingProvider> {
    let engine = ProverEngine::from_env().context("init ProverEngine (MIDNIGHT_DATA_DIR)")?;
    Ok(EngineProvingProvider::new(Arc::new(engine)))
}

/// Outcome of a session submission. `event` is the node-client event
/// describing the requested stage; `raw_tx_bytes` is the wire-encoded
/// transaction handed to the node (kept so callers can persist it
/// alongside the pending-tx + tx-history records).
pub struct SubmissionOutcome {
    pub event: SubmissionEvent,
    pub raw_tx_bytes: Vec<u8>,
}

/// Sign, prove, serialize, submit, and wait for the requested stage.
/// Returns the bytes alongside the event so the caller can record the
/// submission into a disk store if desired (best-effort path; see
/// CLI's `record_submission`).
pub async fn submit_signed_recipe(
    session: &WalletSession,
    recipe: UnprovenTransactionRecipe,
    stage: SubmissionStage,
) -> Result<SubmissionOutcome> {
    let signed_recipe = {
        let mut rng = rand::rngs::OsRng;
        sign_recipe(recipe, &session.wallet.signing_key, &mut rng)
            .map_err(|e| anyhow!("sign_recipe: {e}"))?
    };
    let engine = build_engine_provider()?;
    let finalized = finalize_facade_recipe(&signed_recipe, engine)
        .map_err(|e| anyhow!("finalize_recipe: {e}"))?;
    let bytes = serialize_finalized(&finalized).map_err(|e| anyhow!("serialize_finalized: {e}"))?;
    let bytes_for_record = bytes.clone();

    let event = submit_finalized(session.node.as_ref(), bytes, SubmissionOptions { stage })
        .await
        .map_err(|e| translate_submission_error(e, &session.network.name))?;

    Ok(SubmissionOutcome {
        event,
        raw_tx_bytes: bytes_for_record,
    })
}

fn translate_submission_error(err: WalletError, network: &str) -> anyhow::Error {
    anyhow!("submission to {network} failed: {err}")
}

/// Poll budget for [`wait_for_native_balance`] / [`wait_for_dust_balance`].
/// 60s matches the indexer-sync ceiling; per-iteration sleep is short
/// enough to land within one block on local-dev.
const WAIT_POLL_INTERVAL: StdDuration = StdDuration::from_secs(2);

/// Re-sync `session` until its native NIGHT available balance is at
/// least `min_amount`, or [`INDEXER_SYNC_TIMEOUT`] elapses. Used by
/// the faucet between NIGHT transfer + DUST registration to wait out
/// the indexer's index-after-in-block lag.
///
/// Each poll re-syncs from genesis (no persistence) — the wait helper
/// is intentionally stateless so it works against any host's
/// snapshot strategy.
pub async fn wait_for_native_balance(
    session: &WalletSession,
    min_amount: u128,
) -> Result<SyncedWallet> {
    let native = TokenType::new("native");
    let deadline = tokio::time::Instant::now() + INDEXER_SYNC_TIMEOUT;
    let mut last = sync_wallet_fresh(session).await?;
    loop {
        let avail = last.facade.unshielded.available_balance(&native);
        if avail >= min_amount {
            return Ok(last);
        }
        if tokio::time::Instant::now() >= deadline {
            anyhow::bail!(
                "timed out after {}s waiting for {min_amount} NIGHT to land at {}",
                INDEXER_SYNC_TIMEOUT.as_secs(),
                session.wallet.bech32_address
            );
        }
        tokio::time::sleep(WAIT_POLL_INTERVAL).await;
        last = sync_wallet_fresh(session).await?;
    }
}

/// Re-sync `session` until its DUST balance is at least `min_amount`,
/// or [`INDEXER_SYNC_TIMEOUT`] elapses. Used by the faucet after
/// `register-dust` to confirm dust generation actually started.
pub async fn wait_for_dust_balance(
    session: &WalletSession,
    min_amount: u128,
) -> Result<SyncedWallet> {
    let deadline = tokio::time::Instant::now() + INDEXER_SYNC_TIMEOUT;
    let mut last = sync_wallet_fresh(session).await?;
    loop {
        let avail = crate::dust_wallet_balance(&last.facade.dust, last.block_ts);
        if avail >= min_amount {
            return Ok(last);
        }
        if tokio::time::Instant::now() >= deadline {
            anyhow::bail!(
                "timed out after {}s waiting for DUST to accrue at {}",
                INDEXER_SYNC_TIMEOUT.as_secs(),
                session.wallet.bech32_address
            );
        }
        tokio::time::sleep(WAIT_POLL_INTERVAL).await;
        last = sync_wallet_fresh(session).await?;
    }
}
