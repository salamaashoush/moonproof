---
title: Rust SDK
description: Build and test Midnight contracts natively in Rust with codegen-typed handles, moonproof_testkit::Chain, SimWorld, live ZKIR v3.2 verification, layered witnesses, state diffs, privacy audits, 5D profiling, and invariant fuzzing.
---

# Rust SDK

Moonproof exposes a single top-level application crate (`moonproof`), a single-import dApp facade (`moonproof-dapp`), and dedicated testing crates (`moonproof-test`, `moonproof-testkit`, and `moonproof-simulator`) so your project gets both zero-boilerplate generated contract clients and full circuit simulator control.

## Adding the Dependencies

```toml title="Cargo.toml"
[dependencies]
moonproof = "0.2"
# Or depend on the single-import dApp facade directly:
# moonproof-dapp = "0.2"

[dev-dependencies]
moonproof-test = { version = "0.2", features = ["sandbox"] }
# `zkir-check` is enabled by default in both `moonproof-testkit` and `moonproof-simulator`.
moonproof-testkit = "0.2"
```

### Crate Feature Flags

- **`zkir-check` (default on in `moonproof-testkit` and `moonproof-simulator`):** Compiles contracts to ZKIR v3.2 and verifies live circuit transcripts via `set_zkir_check(true)`.
- **`network` (opt-in on `moonproof-testkit`):** Enables `NetworkChain` (proving, wallet signing, and submission against `localdev`, `preview`, `preprod`, or `mainnet`).
- **`ledger8` (opt-in on `moonproof-testkit` and `moonproof-simulator`):** Switches the isolated `moonproof-ledger` dependency from Ledger 9 (default) to Ledger 8 compatibility builds.

Import the prelude in application code:

```rust title="src/lib.rs"
use moonproof::prelude::*;
```

All `moonproof codegen --lang rust` generated contract modules resolve their runtime, dApp, serde, and test harness types through `moonproof::__codegen` automatically from each contract's compiled `contract.mpir` (`MoonIr`).

## Codegen-Typed Contract Handles (`#[moonproof_test::test]`)

Simulator tests execute Compact `MoonIr` directly in-process in milliseconds. No Docker or proof server is needed.

```rust title="tests/counter_test.rs"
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

Switch any test to the real Docker-backed node, indexer, and proof-server stack with a single attribute:

```rust title="tests/counter_sandbox_test.rs"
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

## Single-Import dApp Facade (`moonproof-dapp`)

Native Rust dApps and backend services do not need to depend on internal workspace crates (`moonproof-runtime`, `moonproof-contracts`, `moonproof-wallet`, `moonproof-ledger`, or `moonproof-prover`) individually. Depend on `moonproof-dapp` and start from `use moonproof_dapp::prelude::*;`:

- **Unified `Client` & `ContractHandle`:** One API across the in-process simulator and live Midnight networks (read-only indexer or signing wallet, local prover or HTTP proof server, state snapshots, and live `ContractStateStream` subscriptions).
- **Off-chain Compact crypto & Merkle proofs:** Built-in helpers for `persistent_hash`, `transient_hash`, `build_merkle_path`, and `historic_merkle_path_from_state` so circuits receiving Merkle proofs stay in lockstep with ledger state.
- **Transaction inspection:** Decode and inspect `ProvenTx` payloads (`decode_proven_tx_bytes`, `inspect_proven_tx`) without pulling in `moonproof-ledger`.
- **Declarative witnesses & project context:** Use `WitnessMap`, `NoWitnesses`, `Project`, and `Session` to wire `moonproof.toml` networks and CLI keystores cleanly.

```rust title="src/dapp_service.rs"
use moonproof_dapp::prelude::*;
use moonproof_dapp::{
    build_merkle_path, degrade_to_transient, historic_merkle_path_from_state, persistent_hash,
    transient_hash, Client, ContractHandle, ProvenTx,
};

// Build a unified client (simulator or live network), compute Compact-compatible
// hashes/Merkle paths off-chain, and inspect `ProvenTx` instances through one crate.
// `persistent_hash` accepts `&[&[u8]]` chunks; `transient_hash` requires canonical
// BLS12-381 scalar elements (convert 32-byte digests with `degrade_to_transient`).
let digest = persistent_hash(&[&my_leaf_bytes[..]]);
let elem = degrade_to_transient(&digest);
let transient = transient_hash(&[elem])?;
```

## Declarative Testing with `moonproof_testkit::Chain`

For multi-contract test suites, live ZKIR v3.2 verification, dynamic witness injection, state diffs, static privacy audits, 5D profiling, cheatcodes, and invariant fuzzing, work directly with `moonproof_testkit::Chain` (async, also powering all foreign SDKs) or `moonproof_simulator::SimWorld` (sync).

### 1. Live ZKIR v3.2 Verification

Enable `set_zkir_check(true)` on a simulator chain to check every root call and cross-contract callee against live ZKIR v3.2 + Halo2 constraints. It fails fast before state commits.

```rust title="tests/zkir_check_test.rs"
use std::path::Path;
use std::sync::Arc;
use moonproof_runtime::NoWitnesses;
use moonproof_testkit::{Account, Artifact, Chain, Holder, RuntimeValue};

fn contract_ref(address: [u8; 32]) -> RuntimeValue {
    RuntimeValue::Object(
        [("bytes".to_owned(), RuntimeValue::Bytes(address.to_vec()))]
            .into_iter()
            .collect(),
    )
}

#[tokio::test]
async fn live_zkir_check_verifies_single_and_cross_contract_calls() {
    let chain = Chain::simulator();
    chain.set_zkir_check(true).expect("enable zkir_check");

    let alice = Account::named(None, "alice").unwrap();
    let adder = chain
        .deploy(
            &Artifact::from_dir("adder", Path::new("managed/adder")).unwrap(),
            RuntimeValue::Null,
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();

    let Holder::Contract(adder_addr) = chain.holder(adder).await.unwrap() else {
        panic!("expected contract holder");
    };
    let caller = chain
        .deploy(
            &Artifact::from_dir("adder_caller", Path::new("managed/adder_caller")).unwrap(),
            contract_ref(adder_addr),
            Arc::new(NoWitnesses),
            RuntimeValue::Null,
            &alice,
        )
        .await
        .unwrap();

    // Direct call produces 1 ZKIR report; cross-contract call verifies both caller and callee.
    let cross = chain.call(caller, "add", RuntimeValue::Int(7), &alice).await.unwrap();
    assert_eq!(cross.calls.len(), 1);
    assert_eq!(cross.zkir_reports.len(), 2);
    assert!(cross.zkir_reports.iter().all(|r| r.instruction_count > 0 && r.halo2_k > 0));

    // Profiler automatically records ZKIR instruction counts and Halo2 k per circuit.
    let summary = chain.profiler_summary().await;
    assert!(summary.iter().all(|p| p.zkir_instructions.is_some() && p.halo2_k.is_some()));

    chain.set_zkir_check(false).expect("disable zkir_check");
}
```

### 2. Layered Dynamic Witnesses

Dynamic overrides layer cleanly on top of your host `Witnesses` implementation, log every invocation (including fallback calls), and compose atomically with both witness snapshots and chain snapshots.

```rust title="tests/layered_witnesses_test.rs"
// Constant override supersedes host callback while preserving private state.
chain.set_witness(id, "localCount", RuntimeValue::Int(777)).await.unwrap();
let r1 = chain.call(id, "incrementBy", RuntimeValue::Int(2), &alice).await.unwrap();
assert_eq!(r1.result, RuntimeValue::Int(777));

// Explicitly rotate private state alongside the observed witness value.
chain
    .set_witness_with_state(id, "localCount", RuntimeValue::Int(888), RuntimeValue::Int(50))
    .await
    .unwrap();

// Scripted FIFO sequence + witness snapshot/revert rewinds both cursor and witness call log.
chain
    .set_witness_sequence(id, "localCount", vec![RuntimeValue::Int(100), RuntimeValue::Int(200)])
    .await
    .unwrap();
let _ = chain.call(id, "incrementBy", RuntimeValue::Int(1), &alice).await.unwrap();

let wsnap = chain.snapshot_witnesses(id).await.unwrap();
let _ = chain.call(id, "incrementBy", RuntimeValue::Int(1), &alice).await.unwrap(); // 200
chain.revert_witnesses(id, wsnap).await.unwrap();
let replayed = chain.call(id, "incrementBy", RuntimeValue::Int(1), &alice).await.unwrap();
assert_eq!(replayed.result, RuntimeValue::Int(200));

// Inspect recorded calls, restore fallback, or clear overrides and log.
let calls = chain.witness_calls(id).await.unwrap();
assert!(!calls.is_empty());
chain.remove_witness(id, "localCount").await.unwrap();
chain.clear_witnesses(id).await.unwrap();
chain.clear_witness_log(id).await.unwrap();
```

When using `moonproof_simulator::SimWorld` synchronously, construct a `DynamicWitnesses::new()` container and pass it to `world.deploy_with_witnesses(...)`, then swap values mid-test with `world.set_witness(&addr, name, value)` or inspect `world.witnesses(&addr)?.call_count(name)`.

### 3. Structured Per-Contract State Diffs

Capture exact ledger deltas per call or across any snapshot window — including cross-contract callees and newly deployed contracts:

```rust title="tests/state_diffs_test.rs"
use moonproof_testkit::{FieldChange, LedgerValue};

let baseline = chain.snapshot().await;

// Cross-contract call mutates both `adder_caller.last` and `adder.total`.
let (outcome, diffs) = chain
    .call_with_diff(caller, "add", RuntimeValue::Int(4), &alice)
    .await
    .unwrap();
assert_eq!(outcome.state_diffs, diffs);

let adder_diff = diffs.iter().find(|d| d.contract_name == "adder").unwrap();
assert!(matches!(adder_diff.diff.changes.get("total"), Some(FieldChange::Modified { .. })));
println!("{}", adder_diff.pretty());

// Diff all changes since `baseline`, including contracts deployed afterwards.
let since = chain.diff_since(baseline).await.unwrap();

// Snapshot every declared ledger field across all deployed contracts.
let all_ledgers = chain.inspect_all_ledgers().await.unwrap();
assert!(all_ledgers.iter().any(|(name, _, fields)| {
    name == "counter" && fields.get("round") == Some(&LedgerValue::Counter(1))
}));
```

### 4. Static Privacy Auditing (`MP001`–`MP005`)

Run static `MP001`–`MP005` analysis on compiled `Artifact` values or deployed contracts. It works on `Chain`, `Arc<dyn ContractChain>`, `SimWorld`, and `CircuitSimulator`.

```rust title="tests/privacy_audit_test.rs"
use std::path::Path;
use moonproof_testkit::{Artifact, AuditRule};

// Assert a clean contract passes with zero medium/high findings.
let vault_art = Artifact::from_dir("vault", Path::new("managed/vault")).unwrap();
let clean = vault_art.assert_privacy_clean().expect("vault passes privacy audit");
assert!(clean.findings.is_empty());

// Inspect raw findings or enforce on a deployed contract via Chain.
let raw = chain.static_audit(contract_id).await.unwrap();
assert!(!raw.findings.iter().any(|f| f.rule == AuditRule::DirectWitnessDisclosure));
chain.assert_privacy_clean(contract_id).await.expect("deployed contract is privacy-clean");
```

### 5. 5D Profiler & Cheatcodes

Control timestamps, exact token balances, caller impersonation, atomic snapshots, and 5D execution profiling on the simulator:

```rust title="tests/cheatcodes_and_profiler_test.rs"
use moonproof_testkit::{Holder, Token};

// Time travel to an exact Unix timestamp (`warp`).
let unlock_at = chain.now().await + 3_600;
chain.warp(unlock_at + 1).await;

// Set an exact token balance (replaces any prior balance).
let bob = Account::named(None, "bob").unwrap();
let bob_holder = Holder::User(bob.user_address());
chain.deal(bob_holder, Token::NIGHT, 300).await.unwrap();
assert_eq!(chain.balance(bob_holder, Token::NIGHT).await, 300);

// One-shot caller override (`prank`) and persistent override (`start_prank` / `stop_prank`).
chain.prank(bob.clone()).await;
chain.call(deposit_contract, "deposit", deposit_args(), &alice).await.unwrap();

chain.start_prank(bob.clone()).await;
chain.call(deposit_contract, "deposit", deposit_args(), &alice).await.unwrap();
chain.stop_prank().await;

// Scoped snapshot: always rolls back state when the async closure completes.
let inside = chain
    .with_snapshot(|c| async move {
        c.call(counter, "increment", RuntimeValue::Null, &alice).await?;
        c.read(counter, "round").await
    })
    .await
    .unwrap();
assert_eq!(inside, RuntimeValue::Int(1));
assert_eq!(chain.read(counter, "round").await.unwrap(), RuntimeValue::Int(0));

// 5D profiler table, JSON, summary, and reset.
println!("{}", chain.profiler_table().await);
let json_report = chain.profiler_json().await;
chain.reset_profiler().await;
```

### 6. Stateful Invariant Fuzzing & Delta-Debugging Shrinking

`chain.invariants()` runs deterministic randomized action campaigns, ignores expected action reverts, checks every invariant after each step, delta-debugs failing sequences into minimal counterexamples (stripping reverted no-op steps and attaching `ContractStateDiff`s), and restores the chain to its initial state afterwards:

```rust title="tests/vault_invariants_test.rs"
use moonproof_testkit::{InvariantConfig, RuntimeValue};

let report = chain
    .invariants()
    .action("deposit", 3, |c, seed| {
        let alice = alice.clone();
        async move {
            let amount = (seed % 10) + 1;
            c.call(vault_id, "deposit", RuntimeValue::Int(i128::from(amount)), &alice)
                .await
                .map(|_| format!("amount={amount}"))
                .map_err(|e| e.to_string())
        }
    })
    .action("forged_deposit", 2, |c, seed| {
        let alice = alice.clone();
        async move {
            let amount = (seed % 5) + 1;
            c.set_witness(vault_id, "wit_guard_sk", RuntimeValue::Bytes(vec![0x99; 32]))
                .await
                .map_err(|e| e.to_string())?;
            c.call(vault_id, "deposit", RuntimeValue::Int(i128::from(amount)), &alice)
                .await
                .map(|_| format!("forged={amount}"))
                .map_err(|e| e.to_string())
        }
    })
    .invariant("total_bounded", |c| async move {
        let RuntimeValue::Int(total) = c.read(vault_id, "total").await.map_err(|e| e.to_string())?
        else {
            return Err("expected counter".to_owned());
        };
        if total <= 500 { Ok(()) } else { Err(format!("unexpected total {total}")) }
    })
    .run(InvariantConfig::new().runs(32).depth(16).seed(0xCAFE_0001).max_shrink_steps(64))
    .await
    .expect("invariant suite executes");

assert!(report.is_ok(), "{}", report.pretty());
```

For lower-level or custom language-bridge integration, `ChainInvariantSession` exposes the same pull-stepper (`next_step()`, `submit_action()`, `submit_invariant()`) over `Arc<dyn ContractChain>`.

### 7. Atomic Batches, Maintenance, Runtime Audit, Coverage & Network Chains

`moonproof-testkit` includes additional production testing primitives on `Chain` and its sibling chain adapters:

- **Atomic `Batch` transactions:** Combine multiple circuit calls into a single atomic unit with `chain.begin_batch().await`, `chain.call_in(&mut batch, id, circuit, args, &alice).await`, `chain.commit_batch(batch).await`, or `chain.abort_batch(batch).await`.
- **Contract maintenance operations:** Test verifier-key rotation and authority handoff directly via `chain.remove_verifier_key(id, "increment").await`, `chain.insert_verifier_key(id, "increment", vk_bytes).await`, and `chain.replace_authority(id, new_signing_key).await`.
- **Runtime transcript auditing & LCOV export:** Enable dynamic transcript scanning with `Chain::simulator().with_privacy_audit_mode(PrivacyAuditMode::Fail)` (or `Off` / `Report`), attach execution traces with `.with_trace_level(...)`, and export collected `Coverage` metrics to standard LCOV format via `coverage.to_lcov()`.
- **`ProviderChain` & `NetworkChain`:** Run `ContractChain` suites against custom proving/storage adapters via `ProviderChain` (`ProviderFactory`, `PrivateStatePersistence`), or against live Midnight endpoints with `NetworkChain` when the `network` feature is enabled.

## Synchronous Multi-Contract Testing (`SimWorld`) & Layer 1 `Simulator`

If you prefer synchronous unit tests without an async runtime, `moonproof_simulator::SimWorld` provides the same Layer 2 circuit capabilities directly over decoded `MoonIr` (`from_cbor_slice` on `contract.mpir`):

```rust title="tests/simworld_test.rs"
use std::sync::Arc;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_runtime_ir::{from_cbor_slice, RuntimeValue};
use moonproof_simulator::{DynamicWitnesses, ExpectedRevert, InvariantConfig, InvariantSuite, SimWorld};

let mut world = SimWorld::new().with_zkir_check(true);
world.warp(Timestamp::from_secs(1_000));

let adder_ir = Arc::new(from_cbor_slice(&std::fs::read("managed/adder/contract.mpir")?)?);
let adder = world.deploy_named("adder", adder_ir, RuntimeValue::Null)?;

let (res, diffs) = world.call_with_diff(&adder, "add", RuntimeValue::Int(5))?;
assert_eq!(res.zkir_reports.len(), 1);
assert!(diffs.contains_key(&adder));

// Expect revert with guaranteed atomic rollback across all contracts.
world.expect_revert(&adder, "invalid_op", RuntimeValue::Null, ExpectedRevert::Any)?;

// Inspect 5D SimProfiler table & static privacy audit.
world.assert_privacy_clean(&adder)?;
println!("{}", world.profiler().pretty_table());
```

`SimWorld` also pairs directly with `moonproof_simulator::InvariantSuite` (`add_action`, `add_invariant`, `suite.run(&mut world, cfg)`), and single-contract tests can use `CircuitSimulator` with `.with_zkir_check(true)`, `fuzz`, `skip`, `prank_once`, `read_ledger`, `inspect_ledger`, `audit`, `assert_privacy_clean`, and `profiler()`.

For **Layer 1 ledger-state replay** (applying pre-built `Transaction` objects against an in-memory Midnight `LedgerState` with mempool draining and block history, without running a node or proof server), use `moonproof_simulator::Simulator` alongside `GenesisMint`, `BlockProductionRequest`, and `StrictnessConfig`:

```rust title="tests/ledger_replay_test.rs"
use moonproof_simulator::{BlockProductionRequest, GenesisMint, Simulator, StrictnessConfig};

let mut sim = Simulator::new("undeployed");
// Pre-fund accounts with `GenesisMint`, submit transactions, and produce blocks
// via `BlockProductionRequest` under configurable `StrictnessConfig` checks.
```
