//! End-to-end integration tests for the funded-genesis-wallet
//! submission path, driven through the [`moonproof_wallet::facade`]
//! surface.
//!
//! Two sub-tests, each `#[ignore]`-gated and skipping silently when the
//! harness isn't reachable:
//!
//! 1. `dust_free_transfer_is_rejected_with_balance_check` — **regression
//!    gate**. Build a transfer with `pay_fees: false` (no dust-balancing
//!    intent), submit it, and assert the chain rejects with
//!    `Invalid transaction with custom error: 138`
//!    (`Malformed(TransactionInvalid::BalanceCheckOutOfBounds)`). If
//!    the error reason ever drifts, we want to know.
//! 2. `funded_transfer_with_dust_fee_reaches_in_block` — the happy path.
//!    Build a transfer with `pay_fees: true`, finalize with a real
//!    [`EngineProvingProvider`] (dust spend needs the
//!    `midnight/dust/spend` ZK proof), submit, assert `InBlock`.
//!
//! Both tests drive the SAME facade-level pipeline:
//! [`fetch_chain_parameters`] → [`fold_unshielded_ticks`] →
//! [`fold_dust_events`] → [`build_facade_transfer_recipe`] →
//! [`sign_recipe`] → [`finalize_recipe`] → [`serialize_finalized`] →
//! [`submit_finalized`]. The only difference between them is the
//! `pay_fees` flag.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures_util::StreamExt;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_unshielded_transactions, UnshieldedTxRaw,
};
use moonproof_node_client::{
    Config as NodeClientConfig, NodeClient, PolkadotNodeClient, SubmissionStage,
};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::shielded::ShieldedState;
use moonproof_wallet::{
    abstractions::NetworkId, build_facade_transfer_recipe, fetch_chain_parameters, finalize_recipe,
    fold_dust_events, fold_unshielded_ticks, serialize_finalized, sign_recipe, submit_finalized,
    CombinedTokenTransfer, DustState, FacadeState, FundedTestWallet, SubmissionOptions, TokenType,
    TransferOptions, TransferSigningKeys, UnshieldedState, UnshieldedTokenTransfer,
};

use midnight_base_crypto::time::{Duration, Timestamp};
use rand::rngs::StdRng;
use rand::SeedableRng;
use url::Url;

const INBLOCK_TIMEOUT_SECS: u64 = 180;
const UNSHIELDED_SYNC_TIMEOUT_SECS: u64 = 60;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

// =====================================================================
// Sub-test 1: dust-free transfer is rejected with BalanceCheckOutOfBounds
// =====================================================================

#[tokio::test]
#[ignore = "requires local midnight network (see scripts/start-local-dev.sh)"]
#[serial_test::serial(harness)]
async fn dust_free_transfer_is_rejected_with_balance_check() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };

    let (facade, params, sender, recipient) = prepare_funded_facade(&endpoints).await;

    // Build with pay_fees: false — no dust balancing intent.
    let bytes = build_and_serialize(facade, &params, &sender, &recipient, 100, false).await;

    let node_url = Url::parse(&endpoints.node_ws_url()).expect("valid ws url");
    let client = PolkadotNodeClient::connect(NodeClientConfig::new(node_url))
        .await
        .expect("connect to local harness node");

    let send = tokio::time::timeout(
        StdDuration::from_secs(INBLOCK_TIMEOUT_SECS),
        client.send_and_wait_for(bytes.clone(), SubmissionStage::InBlock),
    )
    .await
    .expect("submission did not complete within the timeout");

    match send {
        Ok(event) => panic!(
            "dust-free tx unexpectedly reached {}: tx {} — chain may have stopped enforcing dust fees",
            event.stage().as_tag(),
            event.tx_hash()
        ),
        Err(moonproof_node_client::NodeClientError::TransactionInvalid { tx_data, source }) => {
            assert_eq!(tx_data, bytes, "error should carry back the submitted bytes");
            let source_msg = source.as_ref().map(ToString::to_string).unwrap_or_default();
            eprintln!("  expected rejection (dust fee required): {source_msg}");
            assert!(
                source_msg.contains("Invalid transaction with custom error: 138"),
                "expected 'custom error: 138' (BalanceCheckOutOfBounds / DUST fee missing); got: {source_msg:?}"
            );
        }
        Err(other) => panic!(
            "submission failed with unexpected error (expected TransactionInvalid 138 for missing dust fee): {other:?}"
        ),
    }
}

// =====================================================================
// Sub-test 2: funded-transfer-with-dust-fee reaches InBlock
// =====================================================================

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see scripts/start-local-dev.sh)"]
#[serial_test::serial(harness)]
async fn funded_transfer_with_dust_fee_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };

    let (facade, params, sender, recipient) = prepare_funded_facade(&endpoints).await;
    eprintln!("  source genesis address: {}", sender.bech32_address);
    eprintln!("  dest address:           {}", recipient.bech32_address);

    let bytes = build_and_serialize(facade, &params, &sender, &recipient, 100, true).await;
    eprintln!(
        "  built {}-byte facade-balanced transfer — submitting",
        bytes.len()
    );

    let node_url = Url::parse(&endpoints.node_ws_url()).expect("valid ws url");
    let client = PolkadotNodeClient::connect(NodeClientConfig::new(node_url))
        .await
        .expect("connect to local harness node");
    let event = tokio::time::timeout(
        StdDuration::from_secs(INBLOCK_TIMEOUT_SECS),
        submit_finalized(
            &client,
            bytes,
            SubmissionOptions {
                stage: SubmissionStage::InBlock,
            },
        ),
    )
    .await
    .expect("funded-transfer submission timed out")
    .expect("funded-transfer submission failed");

    assert_eq!(event.stage(), SubmissionStage::InBlock);
    let (block_hash, height) = event.block().expect("InBlock carries block info");
    eprintln!(
        "  facade tx landed: tx {} in block {} at height {}",
        event.tx_hash(),
        block_hash,
        height
    );
    assert!(height > 0, "InBlock event must report a real block height");

    // Keep NodeClient's trait item live for clippy's unused-import check.
    let _ = <PolkadotNodeClient as NodeClient>::get_genesis;
}

// =====================================================================
// Shared facade-driven setup + build pipeline
// =====================================================================

/// Drain the indexer subscriptions and seed a [`FacadeState`] with the
/// genesis wallet's current chain view. Returns the facade, the chain
/// parameters, and the sender / recipient wallets.
async fn prepare_funded_facade(
    endpoints: &moonproof_test_fixtures::LocalDevEndpoints,
) -> (
    FacadeState,
    moonproof_wallet::ChainParameters,
    FundedTestWallet,
    FundedTestWallet,
) {
    let sender = FundedTestWallet::genesis(NetworkId::Undeployed)
        .expect("derive genesis wallet from hex seed");
    let recipient = FundedTestWallet::from_hex_seed(
        "0000000000000000000000000000000000000000000000000000000000000007",
        NetworkId::Undeployed,
    )
    .expect("derive destination wallet from hex seed");

    let indexer_http = endpoints.indexer_graphql_url();
    let params = fetch_chain_parameters(&indexer_http)
        .await
        .expect("fetch chain parameters");
    let block_ts = Timestamp::from_secs(params.chain_time_secs);

    let dust_sk = sender.dust_secret_key();
    let zswap_keys = sender.zswap_secret_keys();

    let facade = FacadeState::new(
        ShieldedState::init_empty(&zswap_keys, NetworkId::Undeployed),
        UnshieldedState::empty(),
        DustState::init_empty(params.dust, &dust_sk, NetworkId::Undeployed),
        NetworkId::Undeployed,
    );

    let unshielded_ticks = drain_unshielded(&indexer_http, &sender.bech32_address).await;
    let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), unshielded_ticks)
        .expect("fold unshielded ticks");
    assert!(
        facade.unshielded.available_len() > 0,
        "chain-state sync returned no NIGHT UTXOs for the genesis wallet"
    );

    let dust_blobs = drain_dust(&indexer_http).await;
    assert!(
        !dust_blobs.is_empty(),
        "harness must have at least the master registration's dust events"
    );
    let (facade, _changes) =
        fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).expect("fold dust events");

    (facade, params, sender, recipient)
}

/// Build the facade transfer recipe, sign the unshielded intent,
/// finalize via a real prover, and serialize. `pay_fees` toggles the
/// dust balancing intent.
async fn build_and_serialize(
    facade: FacadeState,
    params: &moonproof_wallet::ChainParameters,
    sender: &FundedTestWallet,
    recipient: &FundedTestWallet,
    amount: u128,
    pay_fees: bool,
) -> Vec<u8> {
    let block_ts = Timestamp::from_secs(params.chain_time_secs);
    let ttl = block_ts + Duration::from_secs(3_600);

    let zswap_keys = sender.zswap_secret_keys();
    let dust_sk = sender.dust_secret_key();

    let keys = TransferSigningKeys {
        shielded_secret_keys: &zswap_keys,
        dust_secret_key: &dust_sk,
        night_signing_key: &sender.signing_key,
        night_verifying_key: &sender.verifying_key,
        sender_owner: sender.owner_bytes(),
    };
    let outputs = vec![CombinedTokenTransfer::Unshielded(vec![
        UnshieldedTokenTransfer {
            token_type: TokenType::new("native"),
            recipient: recipient.owner_bytes(),
            amount,
        },
    ])];

    let mut rng = StdRng::seed_from_u64(0xC0DE_BEEF);
    let (recipe, _facade_after) = build_facade_transfer_recipe(
        &mut rng,
        facade,
        &outputs,
        &keys,
        &TransferOptions {
            ttl,
            current_time: block_ts,
            pay_fees,
        },
    )
    .expect("build facade transfer recipe");

    let signed = sign_recipe(recipe, &sender.signing_key, &mut rng).expect("sign_recipe");

    let engine = build_engine_provider().await;
    let finalized = finalize_recipe(&signed, engine).expect("finalize via real prover");
    serialize_finalized(&finalized).expect("serialize finalized tx")
}

async fn build_engine_provider() -> EngineProvingProvider {
    let engine = ProverEngine::from_env().expect("init ProverEngine from env");
    EngineProvingProvider::new(Arc::new(engine))
}

// =====================================================================
// Subscription drain helpers
// =====================================================================

async fn drain_unshielded(indexer_url: &str, bech32_address: &str) -> Vec<UnshieldedTxRaw> {
    let mut stream = subscribe_unshielded_transactions(indexer_url, bech32_address, None)
        .await
        .expect("open unshieldedTransactions subscription");
    let mut collected = Vec::new();
    let mut last_applied: i64 = 0;
    let mut highest_seen: i64 = 0;
    let deadline =
        tokio::time::Instant::now() + StdDuration::from_secs(UNSHIELDED_SYNC_TIMEOUT_SECS);

    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, stream.next()).await {
            Err(_) => break,
            Ok(None) => break,
            Ok(Some(Err(e))) => panic!("unshieldedTransactions error: {e}"),
            Ok(Some(Ok(tick))) => {
                if tick.is_progress() {
                    if let Some(h) = tick.highest_transaction_id {
                        highest_seen = highest_seen.max(h);
                    }
                    collected.push(tick);
                    if last_applied >= highest_seen {
                        break;
                    }
                    continue;
                }
                if let Some(id) = tick.transaction_id {
                    last_applied = last_applied.max(id);
                }
                collected.push(tick);
            }
        }
    }
    collected
}

async fn drain_dust(indexer_url: &str) -> Vec<String> {
    let mut stream = subscribe_dust_ledger_events(indexer_url, Some(0))
        .await
        .expect("open dustLedgerEvents subscription");
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(DUST_EVENT_TIMEOUT_SECS);
    let mut max_id: i64 = -1;
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(remaining, stream.next()).await {
            Err(_) => break,
            Ok(None) => break,
            Ok(Some(Err(e))) => panic!("dust event stream error: {e}"),
            Ok(Some(Ok(ev))) => {
                if ev.id > max_id {
                    out.push(ev.raw.clone());
                    max_id = ev.id;
                }
                if ev.max_id <= ev.id {
                    break;
                }
            }
        }
    }
    out
}
