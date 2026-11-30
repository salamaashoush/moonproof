# Testing, Tracing & Deep IR Coverage

Moonproof separates fast unit/contract testing from heavy Docker/network integration testing while keeping the **exact same contract API** across all execution layers.

## Three execution layers

| Layer | Flag | Speed | Backing engine |
| --- | --- | --- | --- |
| **Simulator (default)** | `--chain simulator` | ~milliseconds | In-process Rust Compact IR interpreter (`moonproof-simulator`). Zero Docker, zero proving, full snapshots, account impersonation, and time travel. |
| **Local Sandbox** | `--integration` or `--chain localdev` | seconds | Real Docker stack (`midnight-node` + `midnight-indexer` + `moonproof-server`) with real ZK proofs and DUST fees. |
| **Live Network** | `--chain preview` / `--chain preprod` | seconds | Real Midnight testnet using your configured keystore (`--wallet <name>`). |

Run your language's native test runner through `moonproof test` (Cargo, Bun/Vitest, Pytest/unittest, `go test`, Gradle, `swift test`, `dotnet test`, or Minitest):

```bash
# Compiles fresh contracts + runs tests on the simulator
moonproof test

# Skip contract rebuild when only test code changed
moonproof test --no-build

# Filter tests or forward runner-specific flags after `--`
moonproof test increment
moonproof test -- -p my-contracts --nocapture

# Re-run automatically on file changes
moonproof test --watch

# Run tests against a live localdev stack without editing test code
moonproof test --chain localdev --wallet dev
```

## IR Execution Tracing (`-vv`, `-vvv`, `--trace`)

Debug failing assertions, witness return values, and cross-contract call hierarchies directly inside the simulator — with zero overhead when tracing is off:

| Flag | Trace level | Output |
| --- | --- | --- |
| *(default)* | `Off` | Zero runtime overhead. |
| `-vv` | `Calls` | Indented circuit enter/exit frames (including cross-contract callee frames) and revert reasons. |
| `-vvv` or `--trace` | `Full` | Circuit frames, every witness call and observed return value, every ledger ADT op + VM op count, event emissions, and partial traces right up to the exact reverting `assert`. |

```bash
moonproof test -vv
moonproof test -vvv -- --nocapture
moonproof test --trace
```

## Deep Compact IR Coverage (`--coverage`)

Moonproof instruments the Compact IR interpreter directly, giving you **identical deep circuit coverage across all 8 host languages**:

```bash
# Run tests and print the deep IR coverage table + write test-results/coverage.json
moonproof test --coverage

# Export LCOV for Codecov, Coveralls, or VS Code gutters
moonproof test --coverage --coverage-format lcov

# Export structured JSON for dashboards or CI scripts
moonproof test --coverage --coverage-format json

# Enforce a minimum exported-circuit coverage threshold in CI
moonproof test --coverage --coverage-min 80
```

### What Moonproof tracks per contract

1. **Exported circuits & internal helper circuits** — which circuits were called at least once.
2. **Branch arms** — every `if` (`then`/`else`) and `switch` arm hit across the IR.
3. **`assert` pass AND revert counts (`ok/rev`)** — tracks both happy-path passes and negative-test reverts separately! Even when a transaction reverts, Moonproof preserves every hit up to and including the reverting `assert`, then lists **Untested assert reverts** with their exact revert message so you know which security guards lack negative tests.
4. **Ledger ADT operations & event emissions** — every public state read/write and zswap/coin emit exercised.

Example output from a real multi-contract workspace:

```text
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

### Multi-process aggregation

Each test binary or worker writes a per-PID JSON fragment under `MOONPROOF_COVERAGE_DIR`; `moonproof test` merges all fragments automatically once the test runner finishes. You can configure defaults persistently in `moonproof.toml`:

```toml
[test]
output_dir = "test-results"
coverage_min = 80.0
```
