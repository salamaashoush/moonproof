//! Harness-gated integration test for the unshielded transfer pipeline.
//!
//! Uses the local Midnight network (started via `scripts/start-local-dev.sh`)
//! to:
//!
//! 1. Confirm reachability and pull the chain's current time from the latest
//!    indexed block.
//! 2. Build a transfer Intent against that real chain timestamp.
//! 3. Sign + serialize. Asserts the bytes are non-empty.
//!
//! Does NOT submit the resulting tx — submitting requires a funded wallet.
//! A real submission test (genesis-seeded UTXO → sign → submit → wait for
//! in-block) lives in `tests/genesis_submission_integration.rs`.
//! What this test catches:
//!
//! - The chain's reported timestamp is in the right form for `Timestamp::from_secs`.
//! - The serialization output remains non-empty against a real chain TTL value.
//! - End-to-end the pipeline holds together when the chain is involved at all.
//!
//! Marked `#[ignore]`; runs only with `cargo test -- --ignored`. Skips
//! gracefully when the harness isn't reachable.

use moonproof_indexer_client::{HttpIndexerClient, PublicDataProvider};
use moonproof_test_fixtures::require_local_dev;
use moonproof_wallet::unshielded::ledger_adapter::{
    build_intent, build_transaction, serialize_transaction, sign_intent, signing_key_from_bytes,
    IntentParams,
};
use moonproof_wallet::{
    build_transfer_recipe, TokenType, TransactionCostModel, UnshieldedState, UnshieldedTransfer,
    UnshieldedUpdate, UnshieldedUtxo, UtxoId, UtxoMeta, UtxoWithMeta,
};

use midnight_base_crypto::time::{Duration, Timestamp};

use rand::rngs::StdRng;
use rand::SeedableRng;

const SPENDER_SECRET: [u8; 32] = [0x42; 32];
const RECIPIENT: [u8; 32] = [0xCC; 32];

fn native() -> TokenType {
    TokenType::new("native")
}

#[tokio::test]
#[ignore = "requires local midnight network (see scripts/start-local-dev.sh)"]
async fn pipeline_against_real_chain_time() {
    let Some(eps) = require_local_dev().await else {
        return;
    };

    // 1. Pull the latest block to get a sensible TTL anchor.
    let client = HttpIndexerClient::new(&eps.indexer_url).expect("indexer url parses");
    let tip = client
        .block(None)
        .await
        .expect("indexer responds to block(None)");

    // Right after harness start the chain may not yet have any indexed blocks.
    // Either way we proceed with a reasonable default; the test's contract is
    // "the pipeline works against a real chain reachability state", not "the
    // chain has produced blocks yet".
    let chain_now_secs = tip.as_ref().map_or(0, |b| b.timestamp);
    eprintln!(
        "  chain time = {chain_now_secs} (block height = {})",
        tip.as_ref().map_or(-1, |b| b.height)
    );

    let ttl_secs = i128::from(chain_now_secs.saturating_add(3600));
    let ttl = Timestamp::from_secs(0) + Duration::from_secs(ttl_secs);

    // 2. Build the wallet pipeline exactly as the offline test does, but
    //    against the real-chain-derived TTL.
    let signing_key = signing_key_from_bytes(&SPENDER_SECRET).expect("signing key");
    let verifying_key = signing_key.verifying_key();

    let utxo = UtxoWithMeta::new(
        UnshieldedUtxo::new(UtxoId::new([0xAA; 32], 0), 1_000_000, native(), [0xAB; 32]),
        UtxoMeta::new(chain_now_secs, false),
    );
    let state = UnshieldedState::empty()
        .apply_update(&UnshieldedUpdate::success(vec![utxo], vec![]))
        .expect("seed state");

    let recipe = build_transfer_recipe(
        &state,
        [0xAB; 32],
        &[UnshieldedTransfer::new(500, native(), RECIPIENT)],
        native(),
        TransactionCostModel::new(19_314, 19_708),
    )
    .expect("recipe builds");

    let mut rng = StdRng::seed_from_u64(0x00C0_FFEE);
    let intent = build_intent(
        &recipe,
        &IntentParams {
            spender_verifying_key: verifying_key,
            ttl,
        },
        &mut rng,
    )
    .expect("build_intent")
    .expect("non-empty recipe");
    let signed = sign_intent(intent, 1, &[signing_key], &mut rng).expect("sign");
    let tx = build_transaction(signed, 1, "moonproof-test");
    let bytes = serialize_transaction(&tx).expect("serialize");

    assert!(
        !bytes.is_empty(),
        "serialized tx unexpectedly empty against real chain time"
    );

    // We deliberately do not submit. Submission would require this UTXO to
    // exist on chain (it doesn't), and submission validation would correctly
    // reject. The real funded-wallet submission test is
    // `tests/genesis_submission_integration.rs`.
    eprintln!(
        "  pipeline produced a {}-byte signed Transaction (not submitting; not funded)",
        bytes.len()
    );
}
