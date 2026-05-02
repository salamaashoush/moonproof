//! Layer-1 sandbox test — full end-to-end against a live harness.
//!
//! Spins up an isolated node + indexer + proof-server stack via
//! moonproof_harness::Sandbox. UUID-suffixed container names +
//! ephemeral host ports make this safe to run in parallel.
//!
//! Marked `#[ignore]` so default `cargo test` skips it. Opt in:
//!
//!     cargo test -- --ignored
//!
//! Requires a running Docker daemon.

use moonproof_harness::sandbox::{Sandbox, SandboxBuilder};

#[tokio::test]
#[ignore = "requires docker; run with --ignored"]
async fn sandbox_smoke_starts_and_tears_down() {
    let sandbox = Sandbox::start_with(
        SandboxBuilder::new()
            // Skip proof-server for the smoke test — saves ~1 minute on cold start.
            .without_proof_server(),
    )
    .await
    .expect("sandbox starts");

    // Sandbox is live: assert ports were assigned.
    assert!(sandbox.node_rpc_url().is_some(), "node URL");
    assert!(sandbox.indexer_http_url().is_some(), "indexer URL");
    assert!(sandbox.proof_server_url().is_none(), "proof server skipped");

    // Drop teardown happens automatically; explicit shutdown propagates errors.
    sandbox.shutdown().await.expect("sandbox tears down cleanly");
}
