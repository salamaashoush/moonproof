---
status: Implemented
created: 2026-11-30
---

# RFC 0016 — Deep IR Coverage Reporting & Static/Dynamic Privacy Auditing

## Summary

Elevate Moonproof's contract quality and ZK privacy verification from coarse circuit-call counters and runtime byte-matching to two first-class, compiler-grade capabilities built directly over `RuntimeIr`:

1. **Deep IR Coverage (`moonproof test --coverage`)**: Zero-cost-when-off instrumentation inside `moonproof-runtime`'s IR interpreter capturing hit counts for every circuit (exported and internal), branch arm (`Statement::If` and `Expression::If` then/else), assertion (`Expression::Assert` pass vs. revert), ledger ADT operation (`AdtOp`), and event emission (`Emit`). Supports terminal tables, JSON, and LCOV output plus `--coverage-min <pct>` CI gating.
2. **Static + Dynamic Privacy Auditing (`moonproof audit` & `moonproof test --privacy-audit`)**:
   - **Static IR Taint & Information-Flow Analyzer (`crates/contracts/src/audit.rs`)**: Inter-procedural fixed-point taint analysis over `RuntimeIr` (works on both fork `runtime-ir.cbor` and stock `compactc` output via `moonproof-compact-lift`), detecting direct & derived witness disclosure, implicit control-flow leaks on secret branches, weak/constant commitment randomness, and unconstrained witnesses. Emits human diagnostics, JSON, and SARIF 2.1.0.
   - **Dynamic Multi-Process Audit Aggregation (`moonproof-testkit` + `moonproof test`)**: Wires `MOONPROOF_AUDIT_OUT` across all test workers, honors `[audit] allow` in `moonproof.toml`, and renders a unified runtime exposure report alongside `--privacy-audit[=report|fail]`.

## Motivation

### Coverage Gaps Today
`moonproof_testkit::Coverage` currently records only `(contract, exported_circuit) -> { succeeded, reverted, failed }`. A suite can report 100% circuit coverage while leaving error branches untested, assertions never exercised on their revert path, internal helper circuits unvisited, or ledger mutations skipped.

### Privacy Auditing Gaps Today
`moonproof_testkit::PrivacyAudit` currently scans serialized public transcript bytes for raw witness byte substrings (`exposes()`). That catches verbatim leaks at runtime, but cannot detect:
- **Derived leaks** (`witness + 1`, sliced bytes, arithmetic/struct projections, or width casts),
- **Implicit control-flow leaks** (`if (secret_witness == 1) { ledger.write(...) }`),
- **Weak commitment randomness** (`persistentCommit(secret, default<Bytes<32>>)`),
- **Untested paths** where no unit test invoked the leaky branch.

Because Moonproof owns the full typed `RuntimeIr` AST and interpreter, both deep coverage and inter-procedural static taint analysis can be implemented cleanly without modifying `compactc` or adding runtime bloat.

## Design

### 1. Zero-Cost-When-Off IR Coverage Instrumentation (`crates/runtime/src/coverage.rs`)

- **Site Index (`IrCoverageMap`)**: Built lazily once per `IrExecutable` *only* when coverage collection is enabled. Walks every `CircuitBody` in `Arc<RuntimeIr>` in deterministic pre-order, assigning dense `u32` IDs to:
  - Circuits (exported and internal helpers)
  - Branch sites (`Statement::If`, `Expression::If`)
  - Assert sites (`Expression::Assert`, capturing the revert message)
  - Ledger op sites (`Expression::AdtOp`, capturing `field`, `adt`, `operation`)
  - Emit sites (`Expression::Emit`, capturing `event_version`, `event_tag`)
  - Maps each pinned AST node's safe address (`std::ptr::from_ref(node) as usize`, zero `unsafe`) to its dense site ID in an `FxHashMap`.
- **Hit Counters (`IrCoverageHits`)**: Dense `Vec<u64>` arrays (`circuit_calls`, `branch_then`, `branch_else`, `assert_pass`, `assert_fail`, `ledger_op_hits`, `emit_hits`) threaded into `InterpState` as `pub coverage: Option<&'a mut IrCoverageCollector>`.
- **Zero Overhead When Disabled**: When `coverage` is `None`, `IrCoverageMap` is not constructed and interpreter sites execute a single `if let Some(cov) = ...` check.
- **WASM Budget**: `crates/runtime/src/coverage.rs` has zero new external dependencies and adds < 3 KB gzipped to `@moonproof/runtime` WASM (well inside the 800 KB budget).

### 2. Multi-Process Deep Coverage Aggregation & Formats (`crates/testkit/src/coverage.rs`)

- Extends `Coverage` / `CircuitCoverage` with backward-compatible `#[serde(default)]` fields for deep IR stats (`branches`, `asserts`, `ledger_ops`, `emits`, `internal_circuits`) and per-site detail (`AssertHit`, `BranchHit`, `LedgerOpHit`, `EmitHit`).
- Merging across parallel worker files (`coverage-<pid>.json`) sums counts per `(contract, circuit, site_id)`.
- Renderers:
  - `Coverage::summary()` — compact multi-column terminal table (`Circuits`, `Branches`, `Asserts (pass/rev)`, `Ledger Ops`, `Emits`) + uncovered highlights.
  - `Coverage::to_lcov()` — standard LCOV (`FN`/`FNDA`/`BRDA`/`FNF`/`FNH`/`BRF`/`BRH`) for IDE gutters and CI services.
  - `Coverage::report()` — full serde JSON report.
- CLI (`moonproof test`):
  - `--coverage`
  - `--coverage-format <table|json|lcov>` (default `table`; always writes `coverage.json` or `lcov.info` into output dir)
  - `--coverage-min <PCT>` (fails exit code if circuit or branch coverage falls below threshold).

### 3. Static IR Taint & Privacy Analyzer (`crates/contracts/src/audit.rs`)

Analyzes any `&RuntimeIr` directly (loaded from `runtime-ir.cbor` or lifted from stock `contract/index.js` via `moonproof-compact-lift`):

- **Taint Model**:
  - `TaintOrigin`: `Witness(String)` (always active) and `CircuitArg { circuit, param }` (opt-in via `taint_args: true`).
  - `TaintValue`: tracks `direct: BTreeSet<TaintOrigin>` and `derived: BTreeSet<TaintOrigin>`, plus field-level granularity for `Expression::New` / `Expression::EltRef` where possible.
- **Inter-Procedural Fixed-Point**:
  - Iterates over all helper circuits (up to 16 passes) to compute per-circuit `CircuitSummary`:
    - Return taint contributed by each parameter + internal witnesses,
    - Parameter indices flowing into public sinks inside the helper,
    - Whether the helper performs any public side effect (`AdtOp` mutation, `Emit`, `ContractCall`).
- **Cryptographic Sanitizers** (exact `host_symbol` / native names from Compact stdlib):
  - `persistentHash`, `transientHash`, `keccak256`, `sha512`, `hashToCurve`
  - `persistentCommit`, `transientCommit`, `coinCommitment`
  - `ecMulGenerator`, `secp256k1MulGenerator`, `secp256r1MulGenerator`, `curve25519MulGenerator`
  - For `persistentCommit` / `transientCommit`: checks arg 1 (`opening`); if constant (`Literal` / `Default`), emits `WeakCommitmentRandomness` (`High`) and does **not** sanitize taint.
- **Public Sinks**:
  - `Expression::AdtOp` with write/update/remove/coin-check op-class (all `vm:ref` operands and `arguments`) — *and* read lookup keys (passing a secret witness as a public `Map.lookup` / `Set.member` key leaks it in the public transcript!).
  - `Expression::Emit` payload.
  - `Expression::ContractCall` arguments and target address.
  - Exported circuit return value.
- **Rules**:
  - `MP001` (`High`): `direct-witness-disclosure` — raw witness value reaches a public sink unsanitized.
  - `MP002` (`High`): `derived-witness-disclosure` — value derived from a witness reaches a public sink unsanitized.
  - `MP003` (`Medium`): `implicit-control-flow-leak` — branch on a tainted condition performs a public ledger write/emit/cross-contract call or diverges public return value.
  - `MP004` (`High`): `weak-commitment-randomness` — `persistentCommit` / `transientCommit` uses a constant or `default<...>` blinding factor.
  - `MP005` (`Low`): `unconstrained-witness` — witness output is never referenced by any assertion, sanitizer, ledger op, call, or return.
- **Outputs**: Human diagnostics, JSON, and **SARIF 2.1.0** (`$schema`, `runs[].tool.driver.rules`, `runs[].results`).

### 4. Configuration & CLI Surface

- `moonproof.toml` `[audit]` section (`crates/config/src/schema.rs`):
  ```toml
  [audit]
  allow = ["registry.register::secret_id"]
  fail_on = "high"      # high | medium | low | none
  taint_args = false
  ```
- New `moonproof audit` subcommand (`crates/cli/src/commands/audit.rs`):
  - `moonproof audit [--contract <name>] [--dir <path>] [--format human|json|sarif] [--out <file>] [--fail-on high|medium|low|none] [--taint-args] [--no-build] [--ir-source auto|fork|stock]`
- Enhanced `moonproof test`:
  - `--coverage`, `--coverage-format <table|json|lcov>`, `--coverage-min <pct>`
  - `--privacy-audit[=fail|report]` with multi-process `MOONPROOF_AUDIT_OUT` aggregation and `[audit] allow` forwarding via `MOONPROOF_AUDIT_ALLOW`.

## Crate Ownership & Boundary Compliance

- `crates/runtime`: `coverage.rs` (zero-cost IR site map + hit counters, WASM-safe).
- `crates/contracts`: `audit.rs` (static IR taint & privacy analyzer + SARIF/JSON/human formatters; zero WASM impact).
- `crates/config`: `AuditSection` in `schema.rs` + merge in `resolver.rs`.
- `crates/testkit`: Deep IR coverage aggregation/LCOV in `coverage.rs`, multi-process `PrivacyAudit` file I/O + allowlist env loading in `audit.rs`, `Project`/`Chain` wiring.
- `crates/cli`: `commands/audit.rs`, `commands/test.rs` flags & reporting, `js.rs` env forwarding.

## Verification Plan

1. Unit tests for `IrCoverageMap` / `IrCoverageHits` and interpreter branch/assert/op/emit recording in `moonproof-runtime`.
2. Static analyzer unit & fixture tests in `moonproof-contracts` covering all 5 rules (`MP001`–`MP005`), sanitizer clearing (`persistentHash`, `persistentCommit` with witness opening vs. constant opening), inter-procedural helper propagation, and allowlist suppression — plus real-world runs against `predicate_registry`, `identity_registry`, `vault`, `registry`, and `micro_dao`.
3. Integration tests in `moonproof-testkit` verifying deep coverage (branches + assert pass/revert + LCOV) and multi-process `PrivacyAudit` aggregation.
4. Full gates: `cargo clippy --all-targets -- -D warnings` and all 3 `cargo xtask` boundary gates (confirming WASM size remains well under 800 KB gzipped).
