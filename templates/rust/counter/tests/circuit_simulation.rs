//! Layer-2 simulator test — drives the counter circuit in-process.
//!
//! No docker, no proving, no network. The simulator runs the IR
//! interpreter directly against an in-memory contract state. Fast
//! (~ms) — runs on every plain `cargo test`.

#[path = "../src/contracts/mod.rs"]
mod contracts;

// Glob-import so the codegen-emitted `CounterCalls` extension trait
// is in scope alongside `Counter` + `DefaultCounterWitnesses`.
use crate::contracts::counter::*;

#[moonproof_test::test]
async fn increment_advances_round_in_simulator(mut ctx: moonproof_test::TestContext) {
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
