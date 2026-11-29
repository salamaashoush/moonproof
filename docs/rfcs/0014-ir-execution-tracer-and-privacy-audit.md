# RFC 0014: First-Class IR Execution Tracer & Runtime Witness-Exposure Auditor

| Field | Value |
|---|---|
| Status | Implemented |
| Created | 2026-11-30 |
| Related | `crates/runtime/src/trace.rs`, `crates/runtime/src/ir/interp.rs`, `crates/simulator/src/circuit.rs`, `crates/testkit/src/audit.rs`, `crates/testkit/src/chain.rs`, `crates/cli/src/commands/test.rs`, `crates/cli/src/js.rs` |

---

## 1. Problem Statement (Audit Findings)

Prior tracing and privacy-auditing support was bolted onto `crates/testkit/src/chain.rs` as an outer wrapper:
1. `MOONPROOF_TRACE=1` emitted a single summary line (`[moonproof::trace] contract.circuit -> ok (public_bytes=..., events=..., witnesses=...)`) without recording anything inside `crates/runtime/src/ir/interp.rs` — no witness call names/values, no VM/ADT ledger operations, no cross-contract call hierarchy, no emitted event details, and no execution path leading up to an `assert` revert.
2. `MOONPROOF_PRIVACY_AUDIT=1` lived inline inside `Chain` via an ad-hoc `RecordingWitnesses` wrapper with no structured findings type, no report/allowlist mode, and no multi-process aggregation matching `Coverage`.
3. `crates/cli/src/commands/test.rs` dropped both `--trace` and `--privacy-audit` completely for TypeScript/JavaScript projects (`run_builtin` → `crates/cli/src/js.rs`), and `commands/mod.rs` collapsed global `-v` / `-vv` / `-vvv` (`cli.verbose: u8`) into a single `bool` used only by `version`, ignoring `-vv` / `-vvv` on `moonproof test`.

---

## 2. Clean Layered Architecture

### 2.1 `crates/runtime/src/trace.rs` (Zero-Cost When Off, WASM-Safe)

A pure, zero-new-dependency execution trace model inside `moonproof-runtime`:
- `TraceLevel`: `Off`, `Calls` (circuit enter/exit, cross-contract hops, events, asserts), `Full` (+ witness calls with observed values, ADT ledger operations with op counts and read results).
- `TraceEvent`: structured enum (`CircuitEnter`, `CircuitExit`, `WitnessCall`, `LedgerOp`, `EmitEvent`, `CrossContractCall`, `AssertFailed`) carrying `depth: usize` and contract identifier.
- `ExecutionTrace`:
  - `events: Vec<TraceEvent>`
  - `render(&self) -> String` — Foundry-style indented call tree (`├─`, `│`, `└─`, `[REVERT] "..."`) showing every circuit frame, witness invocation, ledger ADT op (`Counter.increment`, `Cell.write`, `Map.insert`, etc.), cross-contract callee hop, and exact revert point.
  - `witness_observations(&self)` — iterator yielding witness invocations directly from the interpreter (including cross-contract trees), eliminating brittle wrapper hacks.
- `InterpState` holds `pub trace: Option<&'a mut ExecutionTrace>`, `pub trace_level: TraceLevel`, and `pub trace_depth: usize`. When `trace` is `None`, every hook is a single branch with zero allocation.
- `eval_contract_call` threads the same `&mut ExecutionTrace` into callee frames at `trace_depth + 1`.
- `IrExecutable` supports `with_trace_level(TraceLevel)` and `execute_circuit_traced` / `execute_call_tree_traced`, attaching `pub trace: Option<ExecutionTrace>` to `ExecuteCircuitResult` and populating caller-supplied `ExecutionTrace` even when execution reverts.

### 2.2 `crates/simulator/src/circuit.rs`

- `CircuitSimulator` adds `with_trace_level(TraceLevel)`, `set_trace_level(TraceLevel)`, and `last_trace(&self) -> Option<&ExecutionTrace>` populated on **both** successful calls and reverts so failures always yield the full call tree leading up to the revert.

### 2.3 `crates/testkit/src/audit.rs` & `crates/testkit/src/chain.rs`

- Extract witness-exposure analysis out of `chain.rs` into a dedicated `crates/testkit/src/audit.rs` module (mirroring `coverage.rs`):
  - `PrivacyAuditMode` (`Off`, `Report`, `Fail`) parsed from `MOONPROOF_PRIVACY_AUDIT` (`0|off`, `report`, `1|true|fail`).
  - `ExposureFinding { contract, circuit, witness, field_path, significant_bytes }`.
  - `PrivacyAudit` thread-safe accumulator with `record`, `findings`, `merge`, `write_to`, `read_from`, `summary()`, and `allow_witness_pattern` for explicitly intended `disclose(...)` fields.
- `CallOutcome` exposes `pub trace: Option<ExecutionTrace>` and `pub exposure_findings: Vec<ExposureFinding>`.
- `Chain` replaces its inline 1-line stub and `RecordingWitnesses` with `CircuitSimulator` tracing + `audit::audit_call(...)`, rendering real `ExecutionTrace::render()` trees on both success and revert.

### 2.4 Unified CLI Plumbing (`crates/cli`)

- Pass `cli.verbose: u8` through `commands::dispatch` to `test::run`.
- Map `-vv` → `MOONPROOF_TRACE=calls`, `-vvv` or `--trace` → `MOONPROOF_TRACE=full`.
- Forward `MOONPROOF_TRACE` and `MOONPROOF_PRIVACY_AUDIT` uniformly in **both** `apply_common_env` (external runners) **and** `js::TestRun` (`run_builtin` for Bun/Vitest).

---

## 3. Verification Plan

1. Runtime unit tests on real fixtures (`counter`, `registry`, `vault`, cross-contract `caller_probe`) verifying:
   - `TraceLevel::Off` produces `None` trace and identical transcripts.
   - `TraceLevel::Full` captures `CircuitEnter`, `WitnessCall`, `LedgerOp`, `CrossContractCall`, `AssertFailed`, and `CircuitExit` in exact order with nested depths.
   - Revert traces preserve all events up to and including `AssertFailed`.
2. Testkit unit tests verifying `Chain::with_trace_level` + `PrivacyAudit` detect raw witness leaks, ignore `MerkleTreePath` and explicitly allowed disclosures, and attach `trace` + `exposure_findings` to `CallOutcome`.
3. CLI unit tests verifying `-vv` / `-vvv` / `--trace` / `--privacy-audit` propagation for both external runners and `js::TestRun`.
