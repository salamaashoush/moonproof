# Rust SDK

Moonproof exposes a single top-level Rust crate (`moonproof`) so application crates never need to depend on internal `moonproof-*` sub-crates.

## Adding the dependency

```toml
[dependencies]
moonproof = "0.1"

[dev-dependencies]
moonproof-test = { version = "0.1", features = ["sandbox"] }
```

Import the prelude:

```rust
use moonproof::prelude::*;
```

All `moonproof codegen --lang rust` generated contract modules resolve their runtime, dApp, serde, and test harness types through `moonproof::__codegen` automatically.

## Simulator tests (`#[moonproof_test::test]`)

Layer-2 simulator tests execute Compact IR directly in-process in milliseconds — no Docker, no proving:

```rust
#[path = "../src/contracts/mod.rs"]
mod contracts;

use crate::contracts::counter::*;

#[moonproof_test::test]
async fn increment_advances_round_in_simulator(mut ctx: moonproof_test::TestContext) {
    let mut counter = ctx
        .deploy::<Counter<DefaultCounterWitnesses>>()
        .await
        .expect("deploy counter");

    assert_eq!(counter.ledger().round().expect("read round"), 0);

    counter.increment().await.expect("call increment");

    assert_eq!(counter.ledger().round().expect("read round"), 1);
}
```

## Sandbox integration tests (`layer = "sandbox"`)

Switch to real Docker-backed node + indexer + proof-server execution with a single macro attribute:

```rust
#[moonproof_test::test(layer = "sandbox")]
async fn increment_advances_round_in_sandbox(mut ctx: moonproof_test::TestContext) {
    let mut counter = ctx
        .deploy::<Counter<DefaultCounterWitnesses>>()
        .await
        .expect("deploy counter");

    counter.increment().await.expect("call increment");
    assert_eq!(counter.ledger().round().expect("read round"), 1);
}
```

Run simulator tests with `moonproof test` and sandbox integration tests with `moonproof test --integration`.

## Working with `moonproof-testkit` directly

For complex multi-contract suites (such as cross-contract calls, custom witness structs, snapshots, time travel, and Merkle path assertions), `moonproof_testkit::Project` gives you direct control over `Simulator` and network chains:

- **`project.simulator()`** — in-process multi-contract chain with `snapshot()` / `restore()`, `advance_time()`, and `account("alice")`
- **`project.connect(network, wallet, None)`** — async live network chain resolving `MOONPROOF_NETWORK` / `default_network` and `MOONPROOF_WALLET` / `[wallet] default_wallet`
- **`chain.with_privacy_audit(...)` / `MOONPROOF_COVERAGE_DIR`** — automatically wired when invoked via `moonproof test --coverage --privacy-audit=fail`
