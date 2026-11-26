//! End-to-end integration test for the shielded (zswap) submission
//! path, driven through the [`moonproof_wallet::facade`] surface.
//!
//! Flow:
//!
//! 1. [`fetch_chain_parameters`] for dust params + chain tip time.
//! 2. Connect to the indexer with a `ViewingKey` (bech32m-encoded
//!    encryption secret key). The indexer returns a session id.
//! 3. Subscribe to `shieldedTransactions(sessionId, index=0)`, drain
//!    relevant + progress ticks, and fold into a [`ShieldedState`] via
//!    [`fold_shielded_ticks`].
//! 4. Drain `dustLedgerEvents` from id=0 and fold via
//!    [`fold_dust_events`].
//! 5. If the wallet has any confirmed shielded coins, build a
//!    self-transfer via [`build_facade_transfer_recipe`] with
//!    `pay_fees: true` (the facade handles both the shielded offer and
//!    the dust-balancing intent). Finalize with a real
//!    [`EngineProvingProvider`], submit via
//!    [`submit_finalized`], and assert `InBlock`.
//! 6. If the wallet has NO shielded coins (fresh-harness case), skip
//!    with an informative message — the chain has no live mechanism to
//!    seed shielded coins at genesis (see the HANDOVER open-question
//!    doc comment for the ecosystem context).
//!
//! The test is `#[ignore]`-gated so it only runs with
//! `cargo test -- --ignored` against a reachable harness.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use futures_util::StreamExt;
use moonproof_indexer_client::{
    subscribe_dust_ledger_events, subscribe_shielded_transactions, HttpIndexerClient,
    PublicDataProvider, ShieldedTxRaw,
};
use moonproof_node_client::{
    Config as NodeClientConfig, NodeClient, PolkadotNodeClient, SubmissionStage,
};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::shielded::{own_shielded_address, ShieldedState};
use moonproof_wallet::{
    build_facade_transfer_recipe, fetch_chain_parameters, finalize_recipe, fold_dust_events,
    fold_shielded_ticks, serialize_finalized, submit_finalized, CombinedTokenTransfer, DustState,
    FacadeState, ShieldedTokenTransfer, SubmissionOptions, TransferOptions, TransferSigningKeys,
    UnshieldedState, Wallet,
};

use moonproof_ledger::base_crypto::time::{Duration, Timestamp};
use rand::rngs::StdRng;
use rand::SeedableRng;
use url::Url;

const INBLOCK_TIMEOUT_SECS: u64 = 180;
const SYNC_TIMEOUT_SECS: u64 = 30;
const DUST_EVENT_TIMEOUT_SECS: u64 = 60;

#[tokio::test]
#[ignore = "requires local midnight network + proof-server (see moonproof dev start)"]
#[serial_test::serial(harness)]
async fn shielded_transfer_reaches_in_block() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };

    // --- Wallet derivation --------------------------------------------
    let wallet =
        Wallet::genesis(NetworkId::Undeployed).expect("derive genesis wallet from hex seed");
    let zswap_keys = wallet.zswap_secret_keys();
    let viewing_key = wallet
        .viewing_key_bech32m()
        .expect("encode viewing key as shield-esk bech32m");
    eprintln!("  shielded viewing key: {viewing_key}");

    // --- Connect to indexer + fetch chain params ----------------------
    let indexer_http = endpoints.indexer_graphql_url();
    let indexer = HttpIndexerClient::new(&indexer_http).expect("indexer url parses");
    let session_id = indexer
        .connect(&viewing_key, None)
        .await
        .expect("indexer accepts viewingKey and returns session id");

    let params = fetch_chain_parameters(&indexer_http)
        .await
        .expect("fetch chain parameters");
    let block_ts = Timestamp::from_secs(params.chain_time_secs);

    // --- Seed facade + drain shielded + dust subscriptions -----------
    let dust_sk = wallet.dust_secret_key();

    let facade = FacadeState::new(
        ShieldedState::init_empty(&zswap_keys, NetworkId::Undeployed),
        UnshieldedState::empty(),
        DustState::init_empty(
            params.ledger_parameters.dust,
            &dust_sk,
            NetworkId::Undeployed,
        ),
        NetworkId::Undeployed,
    );

    let shielded_ticks = drain_shielded(&indexer_http, &session_id).await;
    let facade =
        fold_shielded_ticks(facade, &zswap_keys, shielded_ticks).expect("fold shielded ticks");

    let coin_count = facade.shielded.coin_count();
    eprintln!(
        "  shielded state: {coin_count} confirmed coins, {} pending spends, {} pending outputs",
        facade.shielded.pending_spend_count(),
        facade.shielded.pending_output_count()
    );

    if coin_count == 0 {
        eprintln!(
            "\n  !! NO SHIELDED COINS ON CHAIN FOR THIS WALLET !!\n\
             \n\
             A bootstrap path now exists: deploy the mint contract +\n\
             call mint() — see\n\
             `crates/runtime/tests/mint_then_shielded_transfer_reaches_in_block.rs`.\n\
             That test proves the moonproof pipeline emits a real\n\
             shielded coin commitment on chain (load-bearing assertion:\n\
             zswap-tree advances by exactly one slot per mint call).\n\
             \n\
             This test stays in the wallet crate's test suite and can't\n\
             cross-import moonproof-runtime (would create a dep cycle:\n\
             runtime depends on wallet, wallet's tests can't depend on\n\
             runtime). The mint-then-spend live test instead lives next\n\
             to the contract-runtime integration tests.\n\
             \n\
             For now this test verifies:\n\
             \n\
               - viewing-key (shield-esk) bech32m encoding round-trips the indexer's\n\
                 `connect(viewingKey)` mutation;\n\
               - the shieldedTransactions subscription connects and streams progress ticks;\n\
               - `fold_shielded_ticks` consumes those ticks without errors.\n\
             \n\
             To run the full bootstrap-+-spend flow, run\n\
             `cargo test -p moonproof-runtime --test \
             mint_then_shielded_transfer_reaches_in_block -- --ignored`.\n"
        );
        return;
    }

    // Pick a value that's at most half of our smallest coin.
    let (smallest_value, smallest_type) = facade
        .shielded
        .local()
        .coins
        .iter()
        .map(|(_, qci)| (qci.value, qci.type_))
        .min_by_key(|(v, _)| *v)
        .expect("state.coins non-empty per coin_count > 0");
    assert!(
        smallest_value >= 2,
        "coins must have value >= 2 to build a self-transfer with change"
    );
    let transfer_amount = smallest_value / 2;

    let self_addr = own_shielded_address(&facade.shielded).expect("derive own shielded address");

    // --- Drain dust events + fold into facade --------------------------
    let dust_blobs = drain_dust(&indexer_http).await;
    assert!(
        !dust_blobs.is_empty(),
        "harness should have at least the master's registration dust events"
    );
    let (facade, _changes) =
        fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts).expect("fold dust events");

    // --- Build + sign + finalize + submit via the facade --------------
    let ttl = block_ts + Duration::from_secs(3_600);
    let keys = TransferSigningKeys {
        shielded_secret_keys: &zswap_keys,
        dust_secret_key: &dust_sk,
        night_signing_key: &wallet.signing_key,
        night_verifying_key: &wallet.verifying_key,
        sender_owner: wallet.owner_bytes(),
    };
    let outputs = vec![CombinedTokenTransfer::Shielded(vec![
        ShieldedTokenTransfer {
            token_type: smallest_type,
            recipient: self_addr,
            amount: transfer_amount,
        },
    ])];

    let mut rng = StdRng::seed_from_u64(0x00C0_DEBE_EFC0_FFEE);
    let (recipe, _) = build_facade_transfer_recipe(
        &mut rng,
        facade,
        &outputs,
        &keys,
        &TransferOptions {
            ttl,
            current_time: block_ts,
            pay_fees: true,
        },
    )
    .expect("build facade shielded transfer");

    // Shielded-only transfers don't have unshielded inputs to sign; the
    // dust-balancing intent has no signatures either. `sign_recipe` is
    // still safe to call (it's idempotent for signature-less intents),
    // but we skip it here since there's nothing to sign.
    let engine = build_engine_provider();
    let finalized = finalize_recipe(&recipe, engine)
        .await
        .expect("finalize shielded tx via real prover");
    let bytes = serialize_finalized(&finalized).expect("serialize finalized shielded tx");
    eprintln!(
        "  facade shielded+dust tx serialized to {} bytes — submitting",
        bytes.len()
    );

    let node_url = Url::parse(&endpoints.node_ws_url()).expect("valid ws url");
    let client = PolkadotNodeClient::connect(NodeClientConfig::new(node_url))
        .await
        .expect("connect to node");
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
    .expect("shielded tx submission timed out")
    .expect("shielded tx submission failed");

    assert_eq!(event.stage(), SubmissionStage::InBlock);
    let (block_hash, height) = event.block().expect("InBlock carries block info");
    eprintln!(
        "  shielded tx landed: tx {} in block {} at height {}",
        event.tx_hash(),
        block_hash,
        height
    );
    assert!(height > 0);

    let _ = <PolkadotNodeClient as NodeClient>::get_genesis;
}

// --- Subscription drain helpers --------------------------------------

/// Drain the shielded subscription until we've seen the highest-relevant
/// index reported by a progress tick (or the timeout fires). Returns
/// every tick seen along the way so the caller can re-fold them in one
/// [`fold_shielded_ticks`] call.
async fn drain_shielded(http_url: &str, session_id: &str) -> Vec<ShieldedTxRaw> {
    let mut sub = subscribe_shielded_transactions(http_url, session_id, None)
        .await
        .expect("subscribe to shieldedTransactions");
    let mut out: Vec<ShieldedTxRaw> = Vec::new();

    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(SYNC_TIMEOUT_SECS);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, sub.next()).await {
            Err(_) | Ok(None) => break,
            Ok(Some(Err(e))) => panic!("shielded subscription error: {e:?}"),
            Ok(Some(Ok(tick))) => {
                let is_final_progress = tick.is_progress()
                    && tick.highest_relevant_zswap_end_index == Some(0)
                    && tick.highest_zswap_end_index.unwrap_or(0) > 0;
                out.push(tick);
                if is_final_progress {
                    break;
                }
            }
        }
    }
    out
}

async fn drain_dust(indexer_url: &str) -> Vec<String> {
    let mut stream = subscribe_dust_ledger_events(indexer_url, Some(0))
        .await
        .expect("subscribe to dustLedgerEvents");
    let mut out = Vec::new();
    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(DUST_EVENT_TIMEOUT_SECS);
    let mut max_id_seen: i64 = -1;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, stream.next()).await {
            Err(_) | Ok(None) => break,
            Ok(Some(Err(e))) => panic!("dust event stream error: {e:?}"),
            Ok(Some(Ok(ev))) => {
                if ev.id > max_id_seen {
                    out.push(ev.raw.clone());
                    max_id_seen = ev.id;
                }
                if ev.max_id <= ev.id {
                    break;
                }
            }
        }
    }
    out
}

fn build_engine_provider() -> EngineProvingProvider {
    let engine = ProverEngine::from_env().expect("init ProverEngine from env");
    EngineProvingProvider::new(Arc::new(engine))
}
