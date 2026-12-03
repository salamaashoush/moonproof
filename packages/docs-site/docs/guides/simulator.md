---
title: Circuit Simulator & Invariants
description: In-process Midnight simulator with live ZKIR v3.2 constraint verification, layered dynamic witnesses, 7-ADT state diffs, cheatcodes, static privacy audits, 5D profiling, and delta-debugged invariant fuzzing across 9 languages.
---

# Circuit Simulator & Invariants

Moonproof executes Midnight Compact contracts (`contract.mpir` / `MoonIr`) directly in memory on **MoonVM** in microseconds, with no Docker containers, no local node, and no full SNARK proving required during iteration.

Built natively for **Midnight's ZK architecture**, the simulator pairs fast state-testing primitives (atomic snapshots, time travel, caller impersonation, balance overrides, structured state diffs, and stateful invariant fuzzing) with live ZKIR v3.2 constraint verification, layered private witness overrides, full decoding across all 7 ledger ADTs, programmatic `MP001`–`MP005` privacy audits, and 5D Halo2 `k` profiling.

**Jump to:** [1. `SimWorld`, `Chain` & Layer 1 `Simulator`](#1-multi-contract-simworld--chain) · [2. Live ZKIR v3.2 Check](#2-live-zkir-v32-constraint-verification-set_zkir_check) · [3. Dynamic Witnesses](#3-layered-dynamic-witnesses-dynamicwitnesses) · [4. 7-ADT State Diffs](#4-structured-7-adt-state-diffs--ledger-inspection) · [5. Cheatcodes](#5-cheatcodes) · [6. Privacy Audits](#6-programmatic-static-privacy-audits-mp001mp005) · [7. 5D `SimProfiler`](#7-in-simulator-5d-simprofiler) · [8. Invariant Fuzzing](#8-stateful-invariant-fuzzing--delta-debugging-shrinking) · [9. Batches, Maintenance & `ProviderChain`](#9-atomic-batches-maintenance--providerchain)

## Capability Overview

| Capability | What it gives you | Why it matters on Midnight |
| --- | --- | --- |
| **Multi-Contract `SimWorld` & `Chain`** | Atomic snapshots, cross-contract call trees, and deterministic microsecond execution. | Test multi-contract protocols (`adder_caller` → `adder`) locally before touching Docker or testnets. |
| **Live ZKIR v3.2 Verification** | Toggle `set_zkir_check(true)` to run real `midnight-zkir` v3.2 `IrSource::check` on every root and callee circuit before state commits. | Catch arithmetic, constraint, and public-transcript alignment bugs in milliseconds without full Halo2 proving. |
| **Layered Dynamic Witnesses** | Override any witness with constants, private-state rotations, FIFO sequences, or callbacks on top of host witnesses, with full call logging. | Inject adversarial secrets, malformed Merkle proofs, or replay sequences without rewriting test fixtures. |
| **7-ADT State Diffs & Inspection** | Structured `+` / `-` / `~` diffs per contract across `Counter`, `Cell`, `Map`, `Set`, `List`, `MerkleTree`, and `HistoricMerkleTree`. | Assert exact ledger mutations across caller and callee contracts without manual slot decoding. |
| **Cheatcodes** | Rust `Chain` provides `warp`, `advance`, `deal`, `fund`, `prank`, `start_prank`, `stop_prank`, and `with_snapshot`; the 8 host-language SDKs also add scoped `with_prank` / `withPrank` / `prank_scope` guards. | Control block timestamps, token balances, and `CoinPublicKey` callers deterministically. |
| **Static Privacy Audits (`MP001`–`MP005`)** | Run `static_audit()` and `assert_privacy_clean()` on any `Artifact` or deployed contract on both simulator and network chains. | Fail tests immediately if a witness leaks into public state, returns, or control flow. |
| **In-Simulator 5D `SimProfiler`** | Per-`(contract, circuit)` latency (`min`/`avg`/`p95`/`max`), transcript ops, `popeq` reads, private outputs, events, ledger `RunningCost`, ZKIR instructions, and Halo2 `k`. | Spot proving-key `k` cliffs and storage-cost regressions during unit tests. |
| **Stateful Invariant Fuzzing & Shrinking** | Deterministic weighted fuzzing with expected-revert rollback and 3-stage delta-debugging counterexample shrinking. | Find minimal multi-step exploit sequences with identical PRNG behavior across all 9 SDK languages. |

---

## 1. Multi-Contract `SimWorld` & `Chain`

Moonproof exposes simulation across three complementary layers:

- **`moonproof_testkit::Chain` (and `ContractChain`)** is the async multi-contract chain abstraction backing Rust tests and all 9 SDK languages (`Chain::simulator()` / `simulator()`). Tests written against `ContractChain` run unchanged on the in-process simulator or against `localdev`, `preview`, and `preprod`.
- **`moonproof_simulator::SimWorld` (and single-contract `CircuitSimulator`)** is the synchronous Layer 2 circuit world operating directly on `Arc<MoonIr>` and `ContractAddress` (`deploy`, `deploy_named`, `deploy_with_witnesses`, `call`, `call_named`, `call_with_diff`, `snapshot`, `revert_to`, `expect_revert`). `CircuitSimulator` also provides property-based single-contract fuzzing via `CircuitSimulator::fuzz`.
- **Layer 1 `moonproof_simulator::Simulator`** holds a full in-memory Midnight `LedgerState`, mempool, and block history for transaction-level ledger replay without a node or proof server. Use `GenesisMint` to pre-fund shielded/unshielded balances, `BlockProductionRequest` to produce blocks over pending transactions, and `StrictnessConfig` to control ledger verification strictness.

### Atomic Snapshots & Cross-Contract Call Trees

When a contract invokes another contract (for example, `adder_caller::add` calling `adder::add`), the simulator resolves the entire cross-contract call tree automatically and commits mutated ledger state, private state, ZSwap local state, and token balances **atomically**. If any circuit in the call tree reverts or fails live ZKIR verification, every contract and witness provider rolls back cleanly.

Snapshots captured with `snapshot()` save every deployed contract's ledger state, private state, dynamic witness state (overrides, sequence cursors, and call logs), user balances, block clock, and active prank state. **Snapshots remain reusable** after `revert(snap)`, so one fixture setup can be restored before every test case. Use `with_snapshot` to run exploratory mutations inside a block that always reverts on exit.

In the snippet below, `adder_art`, `caller_art`, and `counter_art` are loaded with `Artifact::from_dir(...)`, `witnesses` / `no_witnesses` are `Arc::new(moonproof_runtime::NoWitnesses)` (see [Rust SDK](/sdks/rust#1-live-zkir-v32-verification) for the full self-contained `contract_ref` helper):

```rust title="tests/snapshots_and_cross_contract.rs"
use std::sync::Arc;
use moonproof_testkit::{Account, Artifact, Chain, Holder, RuntimeValue};

let chain = Chain::simulator();
let alice = Account::named(None, "alice")?;

// Deploy callee (`adder`) and caller (`adder_caller`) into the same world.
let adder = chain.deploy(&adder_art, RuntimeValue::Null, witnesses.clone(), RuntimeValue::Null, &alice).await?;
let Holder::Contract(adder_addr) = chain.holder(adder).await? else { unreachable!() };
let caller = chain.deploy(&caller_art, contract_ref(adder_addr), witnesses, RuntimeValue::Null, &alice).await?;

// Cross-contract call executes `adder_caller::add` -> `adder::add` atomically.
let outcome = chain.call(caller, "add", RuntimeValue::Int(7), &alice).await?;
assert_eq!(outcome.calls.len(), 1);

// `with_snapshot` returns the closure's value and always rolls back state afterward.
let counter = chain.deploy(&counter_art, RuntimeValue::Null, no_witnesses, RuntimeValue::Null, &alice).await?;
let inside = chain
    .with_snapshot(|c| async move {
        c.call(counter, "increment", RuntimeValue::Null, &alice).await?;
        c.call(counter, "increment", RuntimeValue::Null, &alice).await?;
        c.read(counter, "round").await
    })
    .await?;

assert_eq!(inside, RuntimeValue::Int(2));
assert_eq!(chain.read(counter, "round").await?, RuntimeValue::Int(0));
```

---

## 2. Live ZKIR v3.2 Constraint Verification (`set_zkir_check`)

By default, the simulator executes `MoonIr` directly on MoonVM for maximum speed. Enabling `set_zkir_check(true)` (or `Chain::simulator().with_zkir_check(true)`) adds a live **ZKIR v3.2 verification gate** before state commits:

1. Each contract's exported provable circuits are compiled once to ZKIR v3.2 (`IrSource`) and cached alongside their instruction counts and optimal Halo2 `k`.
2. After MoonVM executes a call tree, the simulator constructs the canonical `ProofPreimage` (inputs, outputs, private transcript, `Op::Popeq` read results, public transcript ops, and communications commitment) for the root circuit and every provable cross-contract callee.
3. Each frame is verified directly with `IrSource::check(&preimage)` to confirm both **ZK constraint satisfaction** and exact **public-transcript op alignment**.
4. If verification fails for any frame in the call tree, the simulator **rolls back all ledger, private, balance, and witness mutations** and records the failure in the profiler.

> **Engineering boundary:** Live ZKIR v3.2 checking verifies full arithmetic constraints and transcript alignment via `IrSource::check`, not full Halo2 SNARK proof generation/verification. That makes it orders of magnitude faster than proving while still catching circuit constraint mismatches during unit tests. Live ZKIR checking requires a Ledger 9 build with the `zkir-check` feature enabled.

### `ZkirCheckReport` Fields

Every verified root and callee frame appends a `ZkirCheckReport` to `CallOutcome::zkir_reports` (Rust) or `receipt.zkirReports` (TypeScript):

| Rust Field (`ZkirCheckReport`) | TypeScript Field | Description |
| --- | --- | --- |
| `circuit: String` | `circuit: string` | Name of the verified exported provable circuit. |
| `instruction_count: usize` | `instructionCount: number` | Total ZKIR v3.2 instruction count in the compiled circuit. |
| `halo2_k: u32` | `k: number` | Optimal Halo2 domain exponent `k` (`2^k` constraint rows). |
| `verified_public_ops: usize` | `verifiedPublicOps: number` | Number of public-transcript `impact` ops executed and matched against MoonVM. |
| `guarded_skipped_ops: usize` | `guardedSkippedOps: number` | Number of branch-guarded `impact` ops skipped on untaken branches. |
| `private_transcript_atoms: usize` | `privateTranscriptAtoms: number` | Number of field-element atoms supplied in the private transcript. |

*(Rust and UniFFI bindings expose `halo2_k` / `halo2K` / `Halo2K`, while TypeScript NAPI-RS and Dart FRB (`ZkirCheckReportDto`) expose `k`. Both the TypeScript NAPI object and Dart FRB `ZkirCheckReportDto` also expose `passed`, `publicInputCount` (mapping `verified_public_ops` into `publicInputCount`), and `error`.)*

```ts title="test/zkir-check.test.ts"
import { load, simulator } from "@moonproof/node";
import { describe, expect, test } from "@moonproof/test";

describe("Live ZKIR v3.2 verification", () => {
  test("verifies root and cross-contract callee circuits before commit", async () => {
    const chain = simulator();
    chain.setZkirCheck(true);

    const adder = await chain.deploy(load("./managed/adder"));
    const caller = await chain.deploy(load("./managed/adder_caller"), { args: adder });

    // Direct call produces 1 ZKIR report (`adder::add`).
    const direct = await adder.tx.add(5);
    expect(direct.zkirReports.length).toBe(1);
    expect(direct.zkirReports[0].k).toBeGreaterThan(0);
    await expect(direct).toPassZkirCheck();

    // Cross-contract call verifies BOTH `adder_caller::add` and callee `adder::add`.
    const cross = await caller.tx.add(7);
    expect(cross.zkirReports.length).toBe(2);
    await expect(cross).toPassZkirCheck();
  });
});
```

---

## 3. Layered Dynamic Witnesses (`DynamicWitnesses`)

Midnight contracts depend on off-chain private witnesses that can also rotate local private state. Rewriting witness fixtures for every negative or adversarial test case creates boilerplate quickly.

Moonproof wraps every deployed or joined contract handle in `LayeredWitnesses`, which checks a per-handle `DynamicWitnesses` layer first and falls back transparently to your host witness provider:

1. **Dynamic handler** (`set_witness_handler` / `DynamicWitnesses::set_handler`)
2. **Scripted FIFO sequence** (`set_witness_sequence` / `setWitnessSequence`)
3. **Constant override** (`set_witness` / `set_witness_with_state`)
4. **Host fallback callback** (the witnesses supplied at `deploy` / `join`)

Every invocation (whether served by an override or the fallback callback) is recorded in a single ordered call log (`WitnessCall { name, args, observed, next_private_state }`).

> **Automatic rollback guarantee:** Dynamic witness overrides, scripted sequence read cursors, and witness call logs are captured inside every `Chain::snapshot()` and `SimWorld::snapshot()`. They **roll back automatically** on `chain.revert(...)`, `with_snapshot(...)` exit, and any reverted circuit call.

### Witness Control API

| Operation | Rust (`Chain` / `ContractChain`) | TypeScript (`Contract`) | Behavior |
| --- | --- | --- | --- |
| Constant override | `set_witness(id, name, val)` | `setWitness(name, val)` | Always returns `val`; preserves private state unchanged. |
| Override + state rotation | `set_witness_with_state(id, name, val, next)` | `setWitnessWithState(name, val, next)` | Returns `val` and rotates private state to `next`. |
| Scripted FIFO sequence | `set_witness_sequence(id, name, vec![...])` | `setWitnessSequence(name, [...])` | Yields items in order; errors with `"exhausted"` after the last item. |
| Dynamic callback | `set_witness_handler(id, name, \|args, ps\| ...)` | *(use host witness fn)* | Computes `(observed, next_private_state)` dynamically per call. |
| Scoped auto-revert | `snapshot_witnesses` + `revert_witnesses` | `withWitness(c, map, fn)` / `await using _ = await scopedWitness(c, map)` | Temporarily overrides witnesses and restores previous overrides, cursors, and log on scope exit (even on throw). In Python: `with contract.witness(localCount=777):`. |
| Remove / clear | `remove_witness(id, name)` / `clear_witnesses(id)` | `removeWitness(name)` / `clearWitnesses()` | Drops overrides so calls fall back to host witnesses (keeps call log intact). |
| Audit call log | `witness_calls(id)` / `clear_witness_log(id)` | `witnessCalls()` / `clearWitnessLog()` | Inspect every `(name, args, observed, next_private_state)` call in order. |

```ts title="test/dynamic-witnesses.test.ts"
import { load, simulator } from "@moonproof/node";
import { expect, scopedWitness, test, withWitness } from "@moonproof/test";

test("layered dynamic witnesses, FIFO sequences, scoped guards, and call logs", async () => {
  const chain = simulator();
  const reg = await chain.deploy(load("./managed/registry"), {
    privateState: 10,
    witnesses: {
      localCount: (count: number) => ({ observed: count, next: count + 1 }),
    },
  });

  // 1. Falls back to host callback and records the invocation.
  expect(await reg.incrementBy(2)).toBe(10n);
  expect((await reg.witnessCalls())[0].observed).toBe(10n);

  // 2. Constant override preserves private state (remains 11).
  await reg.setWitness("localCount", 777);
  expect(await reg.incrementBy(2)).toBe(777n);
  expect(await reg.privateState()).toBe(11);

  // 3. Explicit private-state rotation.
  await reg.setWitnessWithState("localCount", 888, 50);
  expect(await reg.incrementBy(1)).toBe(888n);
  expect(await reg.privateState()).toBe(50);

  // 4. Scripted FIFO sequence + witness snapshot/revert rewinds the cursor.
  await reg.setWitnessSequence("localCount", [100, 200]);
  expect(await reg.incrementBy(1)).toBe(100n);
  const wsnap = await reg.snapshotWitnesses();
  expect(await reg.incrementBy(1)).toBe(200n);
  await reg.revertWitnesses(wsnap);
  expect(await reg.incrementBy(1)).toBe(200n);

  // 5. Scoped overrides automatically restore on block or callback exit.
  await reg.removeWitness("localCount");
  const inside = await withWitness(reg, { localCount: 4242 }, () => reg.incrementBy(1));
  expect(inside).toBe(4242n);

  {
    await using _guard = await scopedWitness(reg, { localCount: 9001 });
    expect(await reg.incrementBy(1)).toBe(9001n);
  }
  // Host callback resumes seamlessly from rotated private state 50 -> 51.
  expect(await reg.incrementBy(1)).toBe(50n);
});
```

---

## 4. Structured 7-ADT State Diffs & Ledger Inspection

Every simulated call automatically computes per-contract `ContractStateDiff` entries across every touched contract in the call tree (root and callees) and attaches them to `CallOutcome::state_diffs` / `receipt.stateDiffs`.

You can also request diffs explicitly or inspect the entire chain:

- **`call_with_diff` / `txWithDiff` / `callWithDiff`** executes a circuit and returns `(outcome, Vec<ContractStateDiff>)` (in TypeScript: `{ receipt, diffs }`).
- **`diff_since(snapshot)` / `diffSince(snapshot)`** computes per-contract diffs between any saved `Snapshot` and current chain state, including newly deployed (`+`) or removed (`-`) contracts.
- **`inspect_all_ledgers()` / `inspectAllLedgers()`** decodes every declared ledger field across every primary deployment on the chain.

### All 7 Midnight Ledger ADTs Decoded Automatically

`inspect_ledger` decodes on-chain storage slots directly from each contract's `MoonIr` field descriptors into typed `LedgerValue` variants without requiring generated bindings:

| Compact Ledger ADT | `LedgerValue` Variant | Pretty Diff Rendering |
| --- | --- | --- |
| `Counter` | `LedgerValue::Counter(u64)` | `1` |
| `Cell<T>` | `LedgerValue::Cell(RuntimeValue)` | `true`, `42`, `0x...`, `{ ... }` |
| `Map<K, V>` | `LedgerValue::Map(Vec<(RuntimeValue, RuntimeValue)>)` | `{1 => 100, 2 => 200}` |
| `Set<T>` | `LedgerValue::Set(Vec<RuntimeValue>)` | `Set{3, 9}` |
| `List<T>` | `LedgerValue::List(Vec<RuntimeValue>)` | `[10, 20]` |
| `MerkleTree<N, T>` | `LedgerValue::MerkleTree { root, size, depth }` | `MerkleTree(depth=8, size=4, root=0x...)` |
| `HistoricMerkleTree<N, T>` | `LedgerValue::HistoricMerkleTree { root, size, depth, history_len }` | `HistoricMerkleTree(depth=10, size=2, history=1, root=0x...)` |

### Example Diff Output

`ContractStateDiff::pretty()` formats deterministic `+` (added), `-` (removed), and `~` (modified) lines sorted alphabetically by field name:

```text title="ContractStateDiff::pretty() output"
adder (0x9a4f...c812):
  ~ total: 0 -> 15
counter (0x3b10...e47a):
  + round: 1
vault (0x71de...02f9):
  ~ balances: {} -> {0x01... => 500}
  ~ commitments: MerkleTree(depth=8, size=0, root=0x...) -> MerkleTree(depth=8, size=1, root=0x...)
```

```rust title="tests/state_diffs.rs"
let baseline = chain.snapshot().await;

// Cross-contract call mutates both `adder_caller.last` and `adder.total`.
let (outcome, diffs) = chain
    .call_with_diff(caller, "add", RuntimeValue::Int(4), &alice)
    .await?;
assert_eq!(outcome.state_diffs, diffs);
assert_eq!(diffs.len(), 2);

let adder_diff = diffs.iter().find(|d| d.contract_name == "adder").unwrap();
println!("{}", adder_diff.pretty());

// Diff everything deployed or mutated since `baseline`.
let since = chain.diff_since(baseline).await?;
let all_ledgers = chain.inspect_all_ledgers().await?;
```

In TypeScript, pair `txWithDiff` / `diffSince` with the built-in `toChangeState` matcher:

```ts title="test/state-diffs.test.ts"
const txRes = await caller.txWithDiff.add(4);
await expect(txRes).toChangeState("total", { kind: "modified", after: /^0x040+$/ });
await expect(txRes.receipt).toChangeState("last", /^0x040+$/);
```

---

## 5. Cheatcodes

All simulator cheatcodes operate deterministically in memory and are captured by `snapshot()` / `revert()` (except `profiler` metrics, which accumulate across calls until `reset_profiler()`).

| Cheatcode | Lifetime / Scope | Exact Semantics |
| --- | --- | --- |
| `warp(timestamp_secs)` | Persistent until changed or reverted | Sets the chain block timestamp to an exact Unix timestamp (seconds). Ideal for unlocking `timelock` contracts at exact boundaries. |
| `advance(seconds)` *(or `SimWorld::skip(secs)`)* | Persistent until changed or reverted | Moves the chain clock forward by `seconds` relative to `now()`. |
| `deal(holder, token, amount)` | Persistent until changed or reverted | **Replaces** `holder`'s balance of `token` (e.g., `Token::NIGHT` or a custom unshielded token) with `amount` exactly. Setting `0` removes the balance entry. |
| `fund(holder, token, amount)` | Persistent until changed or reverted | **Adds** `amount` to `holder`'s existing balance of `token` (saturating add). Contrast with `deal`, which overwrites. |
| `prank(account)` | **One-shot** (next call only) | Overrides the effective caller (`CoinPublicKey` and unshielded balance payer) for the very next circuit call, then clears automatically even if the call reverts. |
| `start_prank(account)` | Persistent until `stop_prank()` or snapshot revert | Overrides the effective caller for all subsequent calls until explicitly stopped. |
| `stop_prank()` | Immediate | Clears both active one-shot and persistent caller pranks. |
| `with_prank` / `withPrank` / `prank_scope` *(host SDKs)* | Scoped to closure / context block | Rust `Chain` exposes `prank`, `start_prank`, `stop_prank`, and `with_snapshot`; the 8 host-language SDKs add scoped prank guards that call `start_prank(account)` and guarantee `stop_prank()` in `finally` / `defer` / `__exit__` across TypeScript (`withPrank`), Python (`prank_scope`), Go (`WithPrank`), Kotlin/Swift/Dart (`withPrank`), C# (`ScopedPrankAsync` / `WithPrankAsync`), and Ruby (`with_prank`). |
| `snapshot()` / `revert(snap)` / `with_snapshot` | Reusable checkpoint / scoped block | Saves and restores all contract ledgers, private states, dynamic witnesses + logs, balances, clock, and prank state. |

```rust title="tests/cheatcodes.rs"
// 1. Time travel past a timelock deadline.
let unlock_at = chain.now().await + 3_600;
let lock = chain.deploy(&timelock_art, RuntimeValue::Int(i128::from(unlock_at)), next_nonce, RuntimeValue::Int(0), &alice).await?;
assert!(chain.call(lock, "open", RuntimeValue::Null, &alice).await.is_err());

chain.warp(unlock_at + 1).await;
chain.call(lock, "open", RuntimeValue::Null, &alice).await?;

// 2. `deal` replaces balances (unlike `fund`, which adds).
let bob_holder = Holder::User(bob.user_address());
chain.deal(bob_holder, Token::NIGHT, 500).await?;
chain.deal(bob_holder, Token::NIGHT, 300).await?;
assert_eq!(chain.balance(bob_holder, Token::NIGHT).await, 300);

// 3. One-shot `prank` vs persistent `start_prank` / `stop_prank`.
chain.prank(bob.clone()).await;
chain.call(deposit_contract, "deposit", deposit_args(), &alice).await?; // pays from bob
assert!(chain.call(deposit_contract, "deposit", deposit_args(), &alice).await.is_err()); // back to alice

chain.start_prank(bob.clone()).await;
chain.call(deposit_contract, "deposit", deposit_args(), &alice).await?;
chain.call(deposit_contract, "deposit", deposit_args(), &alice).await?;
chain.stop_prank().await;
```

---

## 6. Programmatic Static Privacy Audits (`MP001`–`MP005`)

You do not need to wait for a separate CLI pass to catch witness privacy leaks. Moonproof exposes its inter-procedural static taint analyzer directly on every `Artifact`, `Chain`, `ContractChain`, and `SimWorld`, so you can assert privacy guarantees right alongside functional assertions in your test suite.

Because static auditing inspects the contract's `MoonIr` artifact directly, **`static_audit()` and `assert_privacy_clean()` work identically on both the local simulator and live network chains** (`localdev`, `preview`, `preprod`).

| Rule | Severity | What it catches |
| --- | --- | --- |
| **`MP001`** | `High` | **Direct witness disclosure:** raw witness bytes flow to `disclose(...)`, public ledger state, `EventEmit`, `CrossContractCall` arguments, or an exported circuit return without one-way sanitization. |
| **`MP002`** | `High` | **Derived witness disclosure:** values derived from a witness without one-way sanitization flow to a public sink. |
| **`MP003`** | `Medium` | **Implicit control-flow leak:** a witness-dependent branch triggers observable public side effects (mutating ledger ADT ops, event emits, cross-contract calls, or helper circuits with public effects). Pure branch-dependent return values are caught by `MP001`/`MP002`. |
| **`MP004`** | `High` | **Weak / constant commitment randomness:** `persistentCommit` or `transientCommit` is called with a compile-time constant or default opening (`is_constant`) instead of secret/witness randomness. |
| **`MP005`** | `Low` | **Unconstrained witness:** a witness value is read without being constrained by an `assert(...)`. |

`assert_privacy_clean()` fails with formatted diagnostics whenever any finding has severity **`Medium` or higher** (`High` / `Medium`).

### Runtime Transcript `PrivacyAudit` & Execution Tracing

Alongside static `MoonIr` checks, `Chain` supports runtime transcript auditing and execution tracing:

- **`Chain::with_privacy_audit_mode(mode)`** enables dynamic `PrivacyAudit` scanning across emitted transcripts and public state using `PrivacyAuditMode::{Off, Report, Fail}`.
- **`Chain::with_trace_level(level)`** attaches `TraceLevel` instrumentation to MoonVM calls (transparently routing traced executions through the instrumented AST walker).

For full CLI options, SARIF export, dynamic transcript auditing, and allowlist syntax, see [Privacy Auditing](/guides/privacy-auditing).

```rust title="tests/privacy_audit.rs"
// Audit an Artifact before deployment.
let report = vault_art.assert_privacy_clean()?;
assert_eq!(report.findings.len(), 0);

// Or audit any deployed contract via `Chain` or `Arc<dyn ContractChain>`.
let raw = chain.static_audit(leaky_id).await?;
assert!(raw.findings.iter().any(|f| f.rule == AuditRule::DirectWitnessDisclosure));

let err = chain.assert_privacy_clean(leaky_id).await.unwrap_err();
assert!(err.to_string().contains("MP001"));
```

```ts title="test/privacy-audit.test.ts"
// Works on both Artifact and deployed Contract handles.
await expect(vaultArtifact).toPassPrivacyAudit();

const deployed = await chain.deploy(registryArtifact, { privateState: 0, witnesses: { localCount } });
const report = await deployed.staticAudit();
expect(report.clean).toBe(false);
expect(report.findings.some((f) => f.rule === "MP001")).toBe(true);
await expect(deployed.assertPrivacyClean()).rejects.toThrow("MP001");
```

---

## 7. In-Simulator 5D `SimProfiler`

Every circuit invocation on `Chain` or `SimWorld` (including cross-contract callee frames and reverted calls) is recorded automatically in `SimProfiler`. Call `profiler_summary()`, `profiler_table()`, `profiler_json()`, or `reset_profiler()` at any point in a test run to inspect execution cost across all dimensions:

- **Timing (`CircuitProfile`):** `calls`, `failures`, `min_us`, `avg_us`, `p95_us`, `max_us` (computed across all calls including reverts).
- **Transcript & Event Pressure:** `avg_public_ops`, `avg_popeq_reads`, `avg_private_outputs`, `avg_emitted_events` (averaged over successful calls so reverts do not dilute real circuit costs).
- **Ledger `RunningCost` / DUST Cost Dimensions:** `avg_compute_time` (picoseconds), `avg_read_time` (picoseconds), `avg_bytes_written`, `avg_bytes_deleted`.
- **Static ZK Metadata:** `zkir_instructions` and `halo2_k` (populated automatically whenever `set_zkir_check(true)` is enabled).

### Example `profiler_table()` Output

```text title="chain.profiler_table() output"
| Contract     | Circuit   | Calls | Avg µs | p95 µs | Pub Ops | Popeqs | Priv | ZKIR Instrs | Halo2 k |
| ------------ | --------- | ----: | -----: | -----: | ------: | -----: | ---: | ----------: | ------: |
| adder        | add       |     3 |    142 |    195 |       6 |      2 |    0 |         218 |      10 |
| adder_caller | add       |     1 |    318 |    318 |       9 |      3 |    0 |         344 |      11 |
| counter      | increment |     2 |     88 |     96 |       4 |      1 |    0 |         124 |       9 |
```

```rust title="tests/profiling.rs"
// Print aligned table or inspect structured `Vec<CircuitProfile>` / JSON.
println!("{}", chain.profiler_table().await);

let rows = chain.profiler_summary().await;
let json: serde_json::Value = serde_json::from_str(&chain.profiler_json().await)?;
assert!(json["total_calls"].as_u64().unwrap() > 0);

// Reset samples between benchmark sections.
chain.reset_profiler().await;
assert!(chain.profiler_summary().await.is_empty());
```

For full deploy-budget simulation (5-dimension block limits, incremental maintenance passes, DUST Specks, and CI regression gating via `.moonproof-profile`), see [Circuit & DUST Profiling](/guides/profiling).

---

## 8. Stateful Invariant Fuzzing & Delta-Debugging Shrinking

Unit tests check scenarios you already thought of. Stateful invariant fuzzing drives your multi-contract system through randomized weighted action sequences and asserts protocol invariants after **every single step**.

### How the Engine Works

1. **Baseline snapshot & check:** Captures the initial chain snapshot and checks every invariant before any action runs.
2. **Deterministic PRNG:** Each run `i` is seeded from `StdRng::seed_from_u64(seed.wrapping_add(i))`, selecting weighted actions and deriving a deterministic `step_seed: u64` per step. Re-running with the same `seed` reproduces the exact failure every time.
3. **Expected-revert rollback:** Before each action, the engine snapshots the chain. If an action returns an error (for example, an unauthorized caller or insufficient balance), the step is rolled back, counted in `reverts_ignored`, and fuzzing continues cleanly.
4. **3-stage delta-debugging shrinking:** When an invariant fails, the engine automatically shrinks the failing trace within `max_shrink_steps` (default `64`):
   - **Stage 1 (`StripReverts`):** Drops all reverted steps and confirms the failure still reproduces.
   - **Stage 2 (`BinaryChunk`):** Removes contiguous half-sized chunks via binary delta debugging.
   - **Stage 3 (`OneByOne`):** Sweeps remaining steps individually until no further step can be removed.
5. **Failure diffs & baseline restore:** Replays the minimal counterexample once to attach exact per-contract `ContractStateDiff`s, then **always reverts the chain back to its initial baseline snapshot** before returning the `ChainInvariantReport`.

### Zero-Callback Pull-Stepper Architecture

Running stateful fuzzers across 9 host languages traditionally breaks down when Rust tries to invoke foreign-language async callbacks across FFI (triggering GC hazards, NAPI thread-safety issues, or UniFFI/FRB async re-entrancy deadlocks).

Moonproof solves this with a **zero-callback pull-stepper**:

```mermaid
sequenceDiagram
  autonumber
  participant Host as Host SDK Loop (9 Languages)
  participant Sess as ChainInvariantSession (testkit)
  participant Drv as InvariantDriver (Rust PRNG + Shrinker)
  participant Chain as Chain / SimWorld

  Host->>Sess: next_step()
  Sess->>Drv: next_directive()
  Drv-->>Sess: SnapshotInitial / SnapshotStep
  Sess->>Chain: snapshot() / revert()
  Drv-->>Sess: RunAction(action_index, step_seed)
  Sess-->>Host: HostInvariantStep::RunAction
  Host->>Chain: execute typed contract call
  Host->>Sess: submit_action(ok, detail)
  Host->>Sess: next_step()
  Drv-->>Sess: CheckInvariant(invariant_index)
  Sess-->>Host: HostInvariantStep::CheckInvariant
  Host->>Sess: submit_invariant(None | Some(violation))
  Note over Drv,Chain: On violation: 3-stage shrinker replays &<br/>captures ContractStateDiffs, then restores baseline
  Sess-->>Host: HostInvariantStep::Finished(ChainInvariantReport)
```

Because `InvariantDriver` owns 100% of the PRNG, action weighting, revert accounting, and shrinking logic while the host language pulls steps on its own native event loop, **all 9 languages produce bit-identical PRNG sequences, identical shrunk counterexamples, and zero FFI callback traps.**

### Rust Example (`Chain::invariants()`)

```rust title="tests/vault_invariants.rs"
use moonproof_testkit::{Chain, InvariantConfig, RuntimeValue};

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
            c.set_witness(vault_id, "wit_guard_sk", RuntimeValue::Bytes(vec![0x99u8; 32]))
                .await
                .map_err(|e| e.to_string())?;
            c.call(vault_id, "deposit", RuntimeValue::Int(i128::from(amount)), &alice)
                .await
                .map(|_| format!("forged={amount}"))
                .map_err(|e| e.to_string())
        }
    })
    .invariant("total_bounded", |c| async move {
        let RuntimeValue::Int(total) = c.read(vault_id, "total").await.map_err(|e| e.to_string())? else {
            return Err("expected integer counter".to_owned());
        };
        if total <= 500 {
            Ok(())
        } else {
            Err(format!("unexpected total {total}"))
        }
    })
    .run(InvariantConfig::new().runs(32).depth(16).seed(0xCAFE_0001).max_shrink_steps(64))
    .await?;

assert!(report.is_ok(), "{}", report.pretty());
```

### TypeScript Example (`invariants(chain)`)

```ts title="test/adder-invariants.test.ts"
import { load, simulator } from "@moonproof/node";
import { expect, invariants, test } from "@moonproof/test";

test("stateful invariant fuzzing shrinks failing counterexamples", async () => {
  const chain = simulator();
  const adder = await chain.deploy(load("./managed/adder"));
  const depositContract = await chain.deploy(load("./managed/token_deposit"));

  const report = await invariants(chain)
    .action("small_add", 3, async (seed) => {
      const amount = (seed % 5n) + 1n;
      await adder.add(amount);
      return `amount=${amount}`;
    })
    .action("large_add", 2, async (seed) => {
      const amount = 15n + (seed % 11n);
      await adder.add(amount);
      return `amount=${amount}`;
    })
    .action("unfunded_deposit", 2, async () => {
      // Expected revert: rolled back automatically and stripped during shrinking.
      await depositContract.deposit(dummyCoin(10n), 100);
      return "deposited";
    })
    .invariant("total_below_40", async () => {
      const total = fieldBytesToBigInt((await adder.ledger.total()) as Uint8Array);
      if (total >= 40n) {
        return `adder total reached ${total} >= 40`;
      }
    })
    .run({ runs: 20, depth: 12, seed: 0xdead_beefn, shrinkBudget: 64 });

  // Inspect shrunk trace, state diffs, or assert passing campaigns with `toHoldAllInvariants()`.
  if (!report.passed) {
    console.error(report.pretty);
  }
});
```

Example rendered failure output (`report.pretty()`):

```text title="ChainInvariantReport::pretty() output"
FAIL: invariant `total_below_40` violated on run 2 (seed=0x00000000deadbef1): adder total reached 43 >= 40
  Campaign: 3 run(s), 29 step(s), 9 revert(s) ignored
  Shrunk sequence: 8 -> 2 step(s)
    [0] large_add(amount=22)
    [1] large_add(amount=21)
  State diffs:
    adder (0x9a4f...c812):
      ~ total: 0x00... -> 0x2b...
```

### Idiomatic Simulator & Invariant DSL Across All 9 Languages

Every language SDK wraps the same `ChainInvariantSession` pull-stepper with native idioms:

| Language | Invariant DSL Entrypoint | Scoped Witness / Prank Helpers | SDK Guide |
| --- | --- | --- | --- |
| **Rust** | `chain.invariants().action(...).invariant(...).run(cfg)` | `with_snapshot`, `snapshot_witnesses` / `revert_witnesses`, `start_prank` / `stop_prank` | [Rust SDK](/sdks/rust) |
| **TypeScript / JS** | `invariants(chain).action(...).invariant(...).run(opts)` | `withWitness`, `scopedWitness` (`await using`), `withPrank`, `withSnapshot` | [TypeScript, Node & WASM](/sdks/typescript) |
| **Python** | `chain.invariants()` (`@suite.action`, `@suite.invariant`, fluent builder) | `with contract.witness(...):`, `with chain.prank_scope(...):`, `with chain.snapshot_scope():` | [FFI Languages](/sdks/ffi-languages) |
| **Go** | `chain.Invariants().Action(...).Invariant(...).Run(cfg)` | `contract.WithWitness(...)`, `chain.WithPrank(...)`, `chain.WithZkirCheck(...)` | [FFI Languages](/sdks/ffi-languages) |
| **Kotlin / JVM** | `chain.invariants { action(...) { }; invariant(...) { } }` | `withWitness`, `withPrank`, `withSnapshot` | [FFI Languages](/sdks/ffi-languages) |
| **Swift** | `try await chain.invariants { ... }` / `chain.invariants()` | `withWitness`, `withPrank`, `withSnapshot` | [FFI Languages](/sdks/ffi-languages) |
| **C# / .NET** | `chain.Invariants().Action(...).Invariant(...).RunAsync(...)` | `WithWitnessAsync`, `WithPrankAsync`, `WithSnapshotAsync` | [FFI Languages](/sdks/ffi-languages) |
| **Ruby** | `chain.invariants { action(...); invariant(...) }` | `with_witness`, `with_prank`, `with_snapshot` | [FFI Languages](/sdks/ffi-languages) |
| **Dart / Flutter** | `(chain.invariants()..action(...)..invariant(...)).run(...)` | `contract.withWitness(...)`, `chain.withPrank(...)`, `chain.withSnapshot(...)` | [Dart & Flutter SDK](/sdks/dart-flutter) |

---

## 9. Atomic Batches, Maintenance & `ProviderChain`

Beyond single-circuit simulation, `moonproof-testkit` and `moonproof-simulator` cover transaction batching, contract maintenance governance, and custom provider pipelines:

- **Atomic `Batch` transactions:** Group multiple circuit calls across one or more contracts with `chain.begin_batch().await`, `chain.call_in(&mut batch, id, circuit, args, &account).await`, `chain.commit_batch(batch).await`, and `chain.abort_batch(batch).await`. On the simulator all mutations land atomically or roll back on abort; on live networks the batch submits as a single transaction.
- **Contract maintenance operations:** Exercise on-chain maintenance authority changes and verifier-key lifecycle directly in tests via `chain.remove_verifier_key(id, circuit)`, `chain.insert_verifier_key(id, circuit, vk_bytes)`, and `chain.replace_authority(id, signing_key)`. Calls to a circuit whose verifier key has been removed fail until a replacement key is inserted.
- **Custom providers with `ProviderChain`:** Implement `ProviderFactory` and `PrivateStatePersistence` to run the same `ContractChain` test suite against custom proving providers, indexers, or external private-state stores.
- **Single-contract property fuzzing (`CircuitSimulator::fuzz`):** For focused single-contract tests without a full `Chain`, `CircuitSimulator::fuzz` drives randomized input generators against a single `IrExecutable` with automatic snapshot rollback and failure reporting.

---

## Next Steps

- Run tests with execution traces, deep IR coverage, watch mode, and CI reporters in [Testing, Tracing & Deep IR Coverage](/guides/testing-and-coverage).
- Configure static/dynamic leak rules and SARIF export in [Privacy Auditing](/guides/privacy-auditing).
- Gate deploy budgets and Halo2 `k` cliffs in CI with [Circuit & DUST Profiling](/guides/profiling).
