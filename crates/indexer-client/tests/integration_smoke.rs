//! Integration smoke tests against a running Midnight indexer.
//!
//! Each test is marked `#[ignore]` so `cargo test` stays green without a
//! live network. Run them with:
//!
//! ```bash
//! moonproof dev start
//! cargo test -p moonproof-indexer-client -- --ignored
//! ```
//!
//! Tests skip silently (print a message, early-return) if the harness isn't
//! reachable — so `cargo test -- --ignored` is still safe in CI flows where
//! docker isn't available.

use futures_util::StreamExt;
use moonproof_indexer_client::{
    subscribe_blocks, subscribe_contract_actions, subscribe_dust_generations,
    subscribe_dust_ledger_events, subscribe_dust_nullifier_transactions,
    subscribe_shielded_nullifier_transactions, subscribe_zswap_ledger_events, BlockOffset,
    HttpIndexerClient, PublicDataProvider, SubscriptionError, TransactionKind, TransactionOffset,
    TransactionResultStatus,
};
use moonproof_test_fixtures::require_local_dev;
use std::time::Duration as StdDuration;

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn latest_block_is_fetchable() {
    let Some(eps) = require_local_dev().await else {
        return;
    };

    let client = HttpIndexerClient::new(&eps.indexer_url).expect("indexer url parses");
    let tip = client
        .block(None)
        .await
        .expect("indexer responds to latest-block query");

    // A freshly-started dev network starts block-producing immediately, but
    // we tolerate an empty-chain window: the query itself returning Ok is
    // the contract we care about here.
    if let Some(block) = &tip {
        assert!(!block.hash.is_empty(), "block hash should be populated");
        assert!(
            block.height >= 0,
            "block height should be non-negative, got {}",
            block.height
        );
    }
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn a_regular_transaction_reports_its_result_by_identifier() {
    let Some(eps) = require_local_dev().await else {
        return;
    };

    // `BlockQuery` carries no transactions, so the genesis block's regular
    // transaction is found with a direct query.
    let genesis: serde_json::Value = reqwest::Client::new()
        .post(eps.indexer_graphql_url())
        .json(&serde_json::json!({
            "query": "{ block(offset: {height: 0}) { transactions { \
                      ... on RegularTransaction { identifiers } } } }"
        }))
        .send()
        .await
        .expect("indexer answers")
        .json()
        .await
        .expect("indexer answers with JSON");
    let identifier = genesis["data"]["block"]["transactions"]
        .as_array()
        .expect("genesis block lists its transactions")
        .iter()
        .find_map(|tx| tx["identifiers"][0].as_str())
        .expect("genesis holds a regular transaction")
        .to_owned();

    let client = HttpIndexerClient::new(&eps.indexer_url).expect("indexer url parses");
    let txs = client
        .transactions(TransactionOffset::Identifier(identifier.clone()))
        .await
        .expect("transactions query succeeds against the live schema");
    let regular = txs
        .iter()
        .filter(|tx| tx.kind == TransactionKind::Regular)
        .find_map(|tx| tx.regular.as_ref())
        .expect("the identifier names a regular transaction");
    assert!(regular.identifiers.contains(&identifier));
    assert_eq!(
        regular.transaction_result.status,
        TransactionResultStatus::Success,
        "genesis applied whole"
    );
    assert_eq!(regular.transaction_result.segments, Vec::new());
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn block_by_height_zero_returns_a_block_eventually() {
    let Some(eps) = require_local_dev().await else {
        return;
    };

    let client = HttpIndexerClient::new(&eps.indexer_url).expect("indexer url parses");

    // Block 0 may not yet be indexed the instant the harness starts. Poll up
    // to ~10s — plenty of slack for CI and slow laptops.
    let mut found = None;
    for _ in 0..20 {
        if let Ok(Some(b)) = client.block(Some(BlockOffset::Height(0))).await {
            found = Some(b);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    let b = found.expect("genesis block should be fetchable within 10s");
    assert_eq!(b.height, 0, "block 0 should have height 0");
    assert!(!b.hash.is_empty(), "genesis hash should be populated");
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn nonexistent_block_height_returns_none() {
    let Some(eps) = require_local_dev().await else {
        return;
    };

    let client = HttpIndexerClient::new(&eps.indexer_url).expect("indexer url parses");

    // A height far beyond anything the dev network has produced — should be
    // a successful query with `None` rather than a GraphQL error.
    //
    // `BlockOffset.height` is an `Int` in the GraphQL schema, which since
    // the 4.2.0 indexer is validated as a `u32` (`0..=4294967295`). Using
    // `i64::MAX / 2` would overflow and come back as a GraphQL parse
    // error. `u32::MAX` stays in-range and is still far beyond any block
    // the harness produces in an integration test.
    let far_future = client
        .block(Some(BlockOffset::Height(i64::from(u32::MAX))))
        .await
        .expect("query succeeds even when the block doesn't exist");
    assert!(
        far_future.is_none(),
        "block in the far future should be None"
    );
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn zswap_merkle_tree_collapsed_update_is_callable() {
    let Some(eps) = require_local_dev().await else {
        return;
    };

    let client = HttpIndexerClient::new(&eps.indexer_url).expect("indexer url parses");

    // `(0, 0)` is the empty range; the indexer should still return a well-
    // formed MerkleTreeCollapsedUpdate (possibly with a length-0 `update` blob).
    let update = client
        .zswap_merkle_tree_collapsed_update(0, 0)
        .await
        .expect("zswap merkle query succeeds on empty range");
    assert_eq!(update.start_index, 0);
    assert_eq!(update.end_index, 0);
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn dust_ledger_events_subscription_handshake_succeeds() {
    // Pure handshake test: open the WebSocket, complete connection_init →
    // connection_ack → subscribe, and either receive at least one event
    // OR cleanly time out after 5s. The harness may have no dust events
    // yet (genesis state has only NIGHT/ClaimRewards), so an empty
    // stream within the timeout is the green outcome — we're testing
    // that the subprotocol round-trip works end-to-end, not chain state.
    let Some(eps) = require_local_dev().await else {
        return;
    };

    // The fixture's `indexer_url` is the base origin; the GraphQL endpoint
    // lives under /api/v4/graphql, and our subscription helper derives the
    // ws URL by adding /ws to anything ending in /graphql. The
    // fixture-provided helper builds the right path.
    let graphql_url = eps.indexer_graphql_url();
    let mut stream = subscribe_dust_ledger_events(&graphql_url, None)
        .await
        .expect("subscription opens and ack completes");

    let next = tokio::time::timeout(StdDuration::from_secs(5), stream.next()).await;
    match next {
        Err(_elapsed) => {
            // Empty stream within the timeout — handshake worked, no
            // events were waiting. Green.
            eprintln!("  no events within 5s window (expected on a fresh harness)");
        }
        Ok(None) => {
            // Server closed cleanly with `complete`. Also fine — confirms
            // the parser handled the terminal frame.
            eprintln!("  subscription completed cleanly");
        }
        Ok(Some(Ok(ev))) => {
            // We got a real event — also fine, just sanity-check shape.
            assert!(!ev.kind.is_empty(), "event kind should be populated");
            assert!(!ev.raw.is_empty(), "raw should be a hex blob");
            eprintln!("  observed dust event id={} kind={}", ev.id, ev.kind);
        }
        Ok(Some(Err(SubscriptionError::WebSocket(e)))) => {
            panic!("WebSocket error during subscription: {e}");
        }
        Ok(Some(Err(other))) => panic!("subscription error: {other}"),
    }
}

// =====================================================================
// Subscription handshake smokes for the newly-landed surfaces.
//
// Each test follows the same pattern as the dust-ledger smoke above:
// open the stream, wait up to 5s for a tick, accept "empty within
// timeout" as green. We're verifying the handshake + parser, not chain
// state.
// =====================================================================

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn blocks_subscription_handshake_succeeds() {
    let Some(eps) = require_local_dev().await else {
        return;
    };
    let graphql_url = eps.indexer_graphql_url();
    let mut stream = subscribe_blocks(&graphql_url, None)
        .await
        .expect("blocks subscription opens");

    let next = tokio::time::timeout(StdDuration::from_secs(10), stream.next()).await;
    match next {
        Err(_) => eprintln!("  no blocks within 10s"),
        Ok(None) => eprintln!("  stream ended cleanly"),
        Ok(Some(Ok(b))) => {
            assert!(!b.hash.is_empty(), "block hash should be populated");
            assert!(b.height >= 0, "block height should be non-negative");
            eprintln!("  observed block height={} hash={}", b.height, b.hash);
        }
        Ok(Some(Err(e))) => panic!("blocks subscription error: {e}"),
    }
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn zswap_ledger_events_subscription_handshake_succeeds() {
    let Some(eps) = require_local_dev().await else {
        return;
    };
    let graphql_url = eps.indexer_graphql_url();
    let mut stream = subscribe_zswap_ledger_events(&graphql_url, None)
        .await
        .expect("zswapLedgerEvents subscription opens");

    // Fresh harness has no shielded coins → likely empty. Tolerate both.
    let next = tokio::time::timeout(StdDuration::from_secs(5), stream.next()).await;
    match next {
        Err(_) => eprintln!("  no zswap events within 5s (expected on fresh harness)"),
        Ok(None) => eprintln!("  stream ended cleanly"),
        Ok(Some(Ok(ev))) => {
            assert!(!ev.raw.is_empty(), "event raw should be populated");
            eprintln!("  observed zswap event id={}", ev.id);
        }
        Ok(Some(Err(e))) => panic!("zswap-events subscription error: {e}"),
    }
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn contract_actions_subscription_handshake_succeeds() {
    let Some(eps) = require_local_dev().await else {
        return;
    };
    let graphql_url = eps.indexer_graphql_url();
    // A dummy 32-byte address — the harness doesn't have any contracts
    // deployed at it. Subscription should still handshake and then
    // stay quiet until we time out.
    let address_hex = "0".repeat(64);
    let mut stream = subscribe_contract_actions(&graphql_url, &address_hex, None)
        .await
        .expect("contractActions subscription opens");

    let next = tokio::time::timeout(StdDuration::from_secs(5), stream.next()).await;
    match next {
        Err(_) => eprintln!("  no actions within 5s (expected — dummy address)"),
        Ok(None) => eprintln!("  stream ended cleanly"),
        Ok(Some(Ok(a))) => {
            // Extremely unlikely on a dummy address, but parse it if it
            // does come through.
            assert!(!a.address.is_empty());
        }
        Ok(Some(Err(e))) => panic!("contractActions subscription error: {e}"),
    }
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn dust_generations_subscription_handshake_succeeds() {
    let Some(eps) = require_local_dev().await else {
        return;
    };
    let graphql_url = eps.indexer_graphql_url();
    // Snapshot a dummy dust address at the current tip. The indexer
    // should emit a single `DustGenerationsProgress` tick and complete.
    let client = HttpIndexerClient::new(&eps.indexer_url).expect("indexer url parses");
    let Some(tip) = client.block(None).await.expect("latest block") else {
        eprintln!("  chain has no blocks yet; skipping");
        return;
    };
    // Bech32m over the SCALE-compact encoding of dust public key 0 —
    // syntactically valid, owns nothing.
    let dust_address = "mn_dust_undeployed1qqceztnc";
    let mut stream = subscribe_dust_generations(&graphql_url, dust_address, &tip.hash, 0)
        .await
        .expect("dustGenerations subscription opens");

    let next = tokio::time::timeout(StdDuration::from_secs(10), stream.next()).await;
    match next {
        Err(_) => eprintln!("  no dust-generations tick within 10s"),
        Ok(None) => eprintln!("  stream ended cleanly"),
        Ok(Some(Ok(tick))) => {
            assert!(
                tick.is_item() || tick.is_dtime_update() || tick.is_progress(),
                "tick must be an item, dtime update, or progress"
            );
            eprintln!("  observed dust-generations tick kind={}", tick.kind);
        }
        Ok(Some(Err(e))) => panic!("dustGenerations subscription error: {e}"),
    }
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn dust_nullifier_transactions_subscription_handshake_succeeds() {
    let Some(eps) = require_local_dev().await else {
        return;
    };
    let graphql_url = eps.indexer_graphql_url();
    // A single 4-byte prefix that's extremely unlikely to match any
    // nullifier. Subscription should handshake and stay empty.
    let prefixes = vec!["deadbeef".to_owned()];
    let mut stream = subscribe_dust_nullifier_transactions(&graphql_url, &prefixes, None, None)
        .await
        .expect("dustNullifierTransactions subscription opens");

    let next = tokio::time::timeout(StdDuration::from_secs(5), stream.next()).await;
    match next {
        Err(_) => eprintln!("  no matches within 5s (expected for dummy prefix)"),
        Ok(None) => eprintln!("  stream ended cleanly"),
        Ok(Some(Ok(m))) => {
            assert!(!m.nullifier_le_bytes.is_empty());
        }
        Ok(Some(Err(e))) => panic!("dustNullifierTransactions subscription error: {e}"),
    }
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn shielded_nullifier_transactions_subscription_handshake_succeeds() {
    let Some(eps) = require_local_dev().await else {
        return;
    };
    let graphql_url = eps.indexer_graphql_url();
    let prefixes = vec!["cafebabe".to_owned()];
    let mut stream = subscribe_shielded_nullifier_transactions(&graphql_url, &prefixes, None, None)
        .await
        .expect("shieldedNullifierTransactions subscription opens");

    let next = tokio::time::timeout(StdDuration::from_secs(5), stream.next()).await;
    match next {
        Err(_) => eprintln!("  no matches within 5s (expected for dummy prefix)"),
        Ok(None) => eprintln!("  stream ended cleanly"),
        Ok(Some(Ok(m))) => {
            assert!(!m.nullifier.is_empty());
        }
        Ok(Some(Err(e))) => panic!("shieldedNullifierTransactions subscription error: {e}"),
    }
}

#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start)"]
async fn a_chain_born_on_ledger_9_has_no_dust_boundary_to_skip() {
    let Some(eps) = require_local_dev().await else {
        return;
    };
    let first =
        moonproof_indexer_client::subscription::first_dust_event_from(&eps.indexer_url, None)
            .await
            .expect("the genesis dust events");
    assert!(first.protocol_version >= 2_000_000, "{first:?}");
    let start = moonproof_indexer_client::subscription::find_dust_timeline_start(
        &eps.indexer_url,
        2_000_000,
    )
    .await
    .expect("probe the dust timeline");
    assert_eq!(start, None);
}

/// The indexer answers the client's keepalive pings, so a subscription
/// with nothing to deliver stays open past two keepalive intervals.
#[tokio::test]
#[ignore = "requires local midnight network (see moonproof dev start); waits 35s"]
async fn an_idle_subscription_survives_keepalive() {
    let Some(eps) = require_local_dev().await else {
        return;
    };
    let tip = moonproof_indexer_client::subscription::first_dust_event_from(&eps.indexer_url, None)
        .await
        .expect("the genesis dust events")
        .max_id;
    let mut stream = moonproof_indexer_client::subscription::subscribe_dust_ledger_events(
        &eps.indexer_url,
        Some(tip + 1_000_000),
    )
    .await
    .expect("open an idle subscription");
    let next = tokio::time::timeout(StdDuration::from_secs(35), stream.next()).await;
    match next {
        Err(_) => {}
        Ok(Some(Ok(_))) => {}
        Ok(other) => panic!("idle subscription ended: {other:?}"),
    }
}
