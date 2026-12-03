---
title: Testing, Tracing & Deep IR Coverage
description: Run Midnight contract tests across simulator, zero-compose Bollard sandboxes, and live testnets with IR execution traces, deep circuit and host-language coverage, watch mode, and CI reporting across all 9 SDK languages.
---

# Testing, Tracing & Deep IR Coverage

Moonproof separates fast local contract testing from Docker sandbox and testnet integration runs while keeping the **exact same contract API** across every execution layer.

> **Looking for in-test simulator APIs?** For live ZKIR v3.2 verification (`set_zkir_check`), layered dynamic witnesses, 7-ADT state diffs, cheatcodes (`warp`, `deal`, `prank`), in-test static privacy audits, 5D profiling, and delta-debugged invariant fuzzing, see the [Circuit Simulator & Invariants](/guides/simulator) guide.

## Three Execution Layers

| Layer | Flag | Speed | Backing engine |
| --- | --- | --- | --- |
| **Simulator (default)** | `--chain simulator` | ~microseconds–milliseconds | In-process Rust `MoonIr` interpreter (`moonproof-simulator` / MoonVM). Zero Docker, zero proving, full snapshots, live ZKIR v3.2 checks, dynamic witnesses, cheatcodes, and invariant fuzzing. |
| **Local Sandbox** | `--integration` (external runners) or `--chain localdev` (TS/JS) | seconds | Zero-compose Bollard Docker stack (`crates/harness`: `midnight-node` + `midnight-indexer` + `moonproof-server`) with real ZK proofs and DUST fees. |
| **Live Network** | `--chain preview` / `--chain preprod` | seconds | Real Midnight testnet using your configured keystore (`--wallet <name>`). |

`moonproof test` automatically dispatches to your project's native test runner across **all 9 supported languages** (Cargo `cargo test`, Bun `bun test` / Vitest, Pytest / `unittest`, `go test`, Gradle, `swift test`, `dotnet test`, RSpec / Minitest, and `dart test` / `flutter test`) or a custom `[scripts] test` override in `moonproof.toml`:

```bash title="Running tests across layers"
# Compile fresh contracts (`contract.mpir` + bindings) and run tests on the simulator
moonproof test

# Skip contract rebuild when only test code changed
moonproof test --no-build

# Filter tests or forward runner-specific flags after `--`
moonproof test increment
moonproof test -- -p my-contracts --nocapture

# Run TypeScript/JS tests against a live localdev stack or select JS runtime explicitly
moonproof test --chain localdev --wallet dev
moonproof test --runtime bun
moonproof test --runtime node

# Spin up an ephemeral Docker sandbox for Rust / Python / Go / FFI integration tests
moonproof test --integration
```

### Zero-compose Bollard sandboxes & warm-cache snapshots

`moonproof test --integration` targets external test runners such as Rust (`cargo test -- --ignored`), Python, Go, and other FFI suites. TypeScript and JavaScript suites switch chains via `--chain` or `[test] chain` instead. Under the hood, `crates/harness` orchestrates containers directly over the Docker API (Bollard) with zero `docker-compose.yml` files required.

- **Automatic endpoint export:** `moonproof test --integration` boots the ephemeral sandbox, waits for health readiness, exports `MOONPROOF_NODE_URL`, `MOONPROOF_INDEXER_URL`, and `MOONPROOF_PROOF_SERVER_URL` to the test process, runs the suite, and tears the containers down cleanly.
- **Warm-cache snapshots (`moonproof-warm/<svc>:<key>`):** `crates/harness` snapshots warmed container state via `docker commit` into local `moonproof-warm/<svc>:<key>` images so repeated integration runs skip cold genesis sync and SRS downloads.

## Watch Mode, Fuzz Scaling & CI Reporting

Iterate continuously on `.compact` contracts, `contract.mpir` artifacts, `moonproof.toml`, and host test files, or scale suites in CI with built-in sharding, retries, snapshot updates, and structured reporters:

```bash title="Watch mode, fuzz runs, and CI flags"
# Re-run automatically on contract or test edits (300ms debounce)
moonproof test --watch

# Scale property / fuzz iterations via MOONPROOF_FUZZ_RUNS
moonproof test --fuzz 256

# Parallel workers (-j / --workers), retries, snapshot updates (-u / --update-snapshots), and sharding (TS/JS)
moonproof test -j 4 --retries 2 --shard 1/4
moonproof test --workers 4 --update-snapshots
moonproof test -u

# Select JavaScript runtime explicitly (bun | node; defaults to MOONPROOF_JS_RUNTIME)
moonproof test --runtime bun

# Emit JUnit XML or JSON test reports
moonproof test --reporter junit -- --reporter-outfile=test-results/junit.xml
moonproof test --reporter json

# Fail the test run if any witness leaks into public transcripts at runtime
moonproof test --privacy-audit=fail
```

## IR Execution Tracing (`-vv`, `-vvv`, `--trace`)

Debug failing assertions, witness return values, and cross-contract call hierarchies directly inside the simulator, with zero runtime overhead when tracing is off:

| Flag | `MOONPROOF_TRACE` | Output |
| --- | --- | --- |
| *(default)* | *(unset)* | Zero runtime overhead. |
| `-vv` | `calls` | Indented circuit enter/exit frames (including cross-contract callee frames) and revert reasons. |
| `-vvv` or `--trace` | `full` | Circuit frames, every witness call and observed return value, every ledger ADT operation + VM op count, event emissions, and partial traces right up to the exact reverting `assert`. |

```bash title="Enabling simulator execution traces"
moonproof test -vv
moonproof test -vvv -- --nocapture
moonproof test --trace
```

## Deep Compact IR Coverage & Host-Language Coverage (`--coverage`)

Moonproof instruments the `MoonIr` interpreter directly, giving you **identical deep circuit coverage across all 9 host languages**, while automatically activating host-language line coverage alongside Compact IR coverage when supported:

- **Rust:** Dispatches to `cargo llvm-cov` automatically (when `cargo-llvm-cov` is installed on `PATH`).
- **Python:** Wires `pytest-cov` automatically for host Python line coverage.
- **Go:** Runs `go test -coverprofile=cover.out` automatically alongside Compact IR coverage.

```bash title="Collecting and gating deep IR coverage"
# Run tests, print the deep IR coverage table, and write test-results/coverage.json
moonproof test --coverage

# Export LCOV (test-results/lcov.info) for Codecov, Coveralls, or VS Code gutters
moonproof test --coverage --coverage-format lcov

# Print machine-readable JSON directly to stdout
moonproof test --coverage --coverage-format json

# Enforce a minimum exported-circuit coverage percentage in CI
moonproof test --coverage --coverage-min 80
```

### What Moonproof Tracks per Contract

1. **Exported circuits & internal helper circuits** record which circuits executed at least once.
2. **Branch arms** cover every `if` (`then`/`else`) and `switch` arm hit across the IR.
3. **`assert` pass AND revert counts (`ok/rev`)** track happy-path passes and negative-test reverts separately. Even when a call reverts, Moonproof preserves every hit up to and including the reverting `assert`, then prints **Untested assert reverts** with exact revert messages so you immediately see which security guards lack negative tests.
4. **Ledger ADT operations & event emissions** record every public state read/write and coin/event emission exercised.

```text title="Example multi-contract coverage output"
IR coverage
  Contract               Circuits         Branches         Asserts (ok/rev)   Ledger Ops     Emits
  --------------------------------------------------------------------------------------------------
  identity_registry      4/16 (25%)       4/12 (33%)       19/5 of 32         30/56 (54%)    n/a
  predicate_registry     7/14 (50%)       5/8 (62%)        45/9 of 53         8/20 (40%)     n/a
  trust_registry         10/19 (53%)      12/28 (43%)      19/7 of 27         49/64 (77%)    n/a
  --------------------------------------------------------------------------------------------------
  Total                  21/49 (43%)      21/48 (44%)      83/21 of 112       87/140 (62%)   n/a
  Internal helpers: 26/61 (43%)
  Untested assert reverts (91):
    - identity_registry.assertOnlyOwner: "Ownable: caller is not the owner"
    ...
  written to test-results/coverage.json
```

### Multi-Process Aggregation & Persistent Defaults

Each test binary or parallel worker writes a per-PID JSON fragment into `test-results/coverage-parts/`, configured via `MOONPROOF_COVERAGE_OUT` (Rust, UniFFI, and Dart) and `MOONPROOF_COVERAGE_DIR` (TypeScript/JS). Once the test runner exits, `moonproof test` merges all fragments automatically into `test-results/coverage.json` (and `test-results/lcov.info` when `--coverage-format lcov` is set).

Configure persistent defaults in `moonproof.toml`:

```toml title="moonproof.toml"
[test]
output_dir = "test-results"
coverage_min = 80.0
privacy_audit = "fail"
```

## Circuit Simulator & 9-Language Declarative Testing

`moonproof test` handles orchestration, traces, coverage, and network switching from the CLI. Inside your test code, the simulator and SDKs provide declarative testing primitives.

- Read [Circuit Simulator & Invariants](/guides/simulator) for multi-contract `SimWorld` and `Chain` snapshots, live ZKIR v3.2 checking (`set_zkir_check`), layered `DynamicWitnesses`, structured 7-ADT state diffs (`call_with_diff` and `diff_since`), `MP001`–`MP005` privacy audits, 5D `SimProfiler`, and delta-debugged invariant fuzzing. Rust `Chain` provides `warp`, `deal`, `prank`, `start_prank`, `stop_prank`, and `with_snapshot`, while the 8 host-language SDKs add scoped `with_prank` / `withPrank` / `prank_scope` guards.
- Read [Multi-Language SDK Overview](/sdks/overview) to see how Rust, TypeScript/Node/WASM, Python, Go, Kotlin, Swift, C#, Ruby, and Dart/Flutter share the same `chain_from_env` / `ChainFromEnv` abstraction, scoped snapshot/witness/prank guards, and zero-callback pull-stepper invariant DSLs.
