//! Layer-1 sandbox integration test — full deploy → call → read
//! flow against an isolated harness, driven by `moonproof-test`.
//!
//! `#[moonproof_test::test(layer = "sandbox")]` expands to a
//! `#[tokio::test]` with `#[ignore]` so default `cargo test` skips
//! the docker-dependent path. Opt in with:
//!
//!     moonproof build                        # produces managed/counter/...
//!     cargo test -- --ignored
//!
//! The first sandbox test in the process spins up the docker
//! harness; subsequent tests reuse it. Tear-down happens on Drop at
//! process exit.

#[path = "../src/contracts/mod.rs"]
mod contracts;

// Glob-import so the codegen-emitted `CounterCalls` extension trait
// is in scope alongside `Counter` + `DefaultCounterWitnesses`. Trait
// methods (`counter.increment()`) only resolve when the trait is
// imported.
use crate::contracts::counter::*;

#[moonproof_test::test(layer = "sandbox")]
async fn deploy_then_increment_then_read(mut ctx: moonproof_test::TestContext) {
    let mut counter = ctx
        .deploy::<Counter<DefaultCounterWitnesses>>()
        .await
        .expect("deploy counter");

    assert_eq!(
        counter.ledger().round().expect("read initial round"),
        0,
        "fresh counter starts at 0"
    );

    counter.increment().await.expect("call increment");

    assert_eq!(
        counter.ledger().round().expect("read post-increment round"),
        1,
        "increment advances counter from 0 to 1"
    );
}
