//! `#[ignore]`-gated smoke tests against a running harness.
//!
//! These exercise only the connectivity + metadata-lookup paths — they do
//! NOT submit transactions. Submission tests live in
//! `crates/wallet/tests/genesis_submission_integration.rs`.

#![cfg(feature = "polkadot")]

use moonproof_node_client::{Config, NodeClient, PolkadotNodeClient};
use moonproof_test_fixtures::require_local_dev;
use url::Url;

#[tokio::test]
#[ignore = "requires local midnight network (see scripts/start-local-dev.sh)"]
async fn polkadot_client_connects_and_fetches_genesis() {
    let Some(endpoints) = require_local_dev().await else {
        return;
    };

    let ws_url = Url::parse(&endpoints.node_ws_url()).expect("node URL should be valid");
    let client = PolkadotNodeClient::connect(Config::new(ws_url))
        .await
        .expect("should connect to the local harness node");

    // `get_genesis()` validates both WebSocket transport + metadata lookup
    // (it calls `at_block(genesis_hash)` and iterates extrinsics by pallet
    // + call name). If the constants `MIDNIGHT_PALLET` / `SEND_MN_TRANSACTION`
    // are wrong, this either returns Ok with zero tx's (pallet/call never
    // match) or surfaces a parse error.
    let genesis = client
        .get_genesis()
        .await
        .expect("genesis fetch should succeed against a healthy node");

    eprintln!(
        "fetched {} midnight extrinsic(s) from genesis block",
        genesis.transactions.len()
    );

    // A real Midnight genesis block contains the initial-state transactions.
    // We assert non-empty because the harness's `standalone` preset mints
    // genesis funds by embedding a Midnight tx in the genesis block's
    // extrinsics — an empty result here would indicate the pallet/call
    // names didn't match metadata.
    assert!(
        !genesis.transactions.is_empty(),
        "expected at least one midnight.send_mn_transaction extrinsic in the genesis block; \
         got zero — check that MIDNIGHT_PALLET and SEND_MN_TRANSACTION match live metadata"
    );

    // Every returned blob should be a non-trivial ledger tx.
    for (idx, tx) in genesis.transactions.iter().enumerate() {
        assert!(
            tx.len() > 4,
            "genesis tx #{idx} decoded as suspiciously short ({} bytes)",
            tx.len()
        );
    }
}
