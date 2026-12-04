---
title: 60-Second Quickstart
description: Scaffold, compile to contract.mpir, simulate, privacy-audit, profile, and deploy a Midnight Compact contract in under a minute.
---

# 60-Second Quickstart

Go from an empty directory to a compiled, tested, privacy-audited, profiled, and locally deployed Midnight Compact contract in under a minute. Every offline step runs natively in-process without Docker or proof generation.

## 1. Scaffold a project

Choose any supported host language (`rust`, `typescript`, `python`, `go`, `kotlin`, `swift`, `csharp`, `ruby`). For Dart and Flutter apps, generate typed bindings with `moonproof codegen --lang dart` and see the [Dart & Flutter SDK guide](/sdks/dart-flutter):

```bash title="Shell"
moonproof init my-counter --language rust
cd my-counter
```

Building a browser dApp? Scaffold a pre-wired React + Vite + Wallet + `@moonproof/wasm` project in one command:

```bash title="Shell"
moonproof init my-dapp --language typescript --template react
```

Each scaffolded project includes:
- **`moonproof.toml`:** Declarative manifest using the 5 built-in Midnight network presets (`localdev`, `localdev-emulator` targeting Android `10.0.2.2`, `preview`, `preprod`, and `mainnet`). When targeting `preprod` or `mainnet` with Blockfrost-backed endpoints, set `BLOCKFROST_PROJECT_ID_PREPROD`, `BLOCKFROST_PROJECT_ID_MAINNET`, or `BLOCKFROST_PROJECT_ID`.
- **`contracts/counter.compact`:** Starter Compact contract with ledger state and exported circuits.
- **Simulator and sandbox tests:** Wired directly to your language's native test runner.
- **`README.md` & `AGENTS.md`:** Workflow reference and structured `--json` verification loop for AI coding agents.

## 2. Compile contracts & generate typed bindings

```bash title="Shell"
moonproof build
```

`moonproof build` runs three stages in order:
1. Compiles every contract under `[contracts.*]` with your pinned `compactc` (injecting `COMPACT_PATH` for `[dependencies]`), producing `contract.mpir` (or stock `contract/index.js` lifted into `MoonIr`).
2. Emits strongly typed contract bindings for every entry in `[[codegen.targets]]`.
3. For **Rust** projects, runs a trailing `cargo build` (pass `--no-cargo` to skip it while iterating on Compact code). Other host languages build with their native tool (`bun`, `pytest`, `go build`, `gradle`, `swift build`, `dotnet build`, etc.).

To rebuild and re-test automatically on every file edit, start watch mode:

```bash title="Shell"
moonproof watch
```

## 3. Run in-process simulator tests

Simulator tests execute `MoonIr` directly on MoonVM in milliseconds with zero Docker containers and zero proving latency:

```bash title="Shell"
# Fast simulator test run
moonproof test

# Enforce deep Compact IR coverage and dynamic runtime privacy leak checks
moonproof test --coverage --privacy-audit=fail

# Print full execution traces (circuit frames, witnesses, ledger ops, reverts)
moonproof test -vvv
```

:::tip
Need cheatcodes (`prank`, `warp`, snapshots), ledger state diffs, live ZKIR constraint verification, or stateful invariant fuzzing with automatic counterexample shrinking? See the [Circuit Simulator & Invariants guide](/guides/simulator).
:::

## 4. Audit privacy & profile circuit budgets

Run static privacy analysis (`MP001`–`MP005`) and exact Halo2/5D block-budget profiling offline before touching a network:

```bash title="Shell"
# Static privacy taint audit over compiled MoonIr (also available as SARIF 2.1.0)
moonproof audit

# Combined offline CI gate: config validation + contract DAG + static privacy audit
moonproof check

# Measure Halo2 k/rows, 85% k-cliff headroom, 5D deploy budgets, and DUST fees
moonproof profile
```

`moonproof profile` writes a `.moonproof-profile` snapshot file. Commit it and run `moonproof profile --check` in CI to catch `k`-cliff crossings, row growth, or DUST budget regressions automatically.

## 5. Deploy to a local Midnight devnet

When you are ready to run full proof generation and on-chain transactions locally:

```bash title="Shell"
# Start local Midnight node + indexer + proof server
moonproof dev start

# Create an encrypted keystore wallet and fund it from genesis (auto-registers DUST)
moonproof wallet new dev
moonproof faucet --wallet dev

# Preview the topological deployment plan as a human table (--dry-run) or CI JSON (--plan)
moonproof deploy --dry-run
moonproof deploy --plan

# Compile stale contracts if needed and deploy
moonproof deploy --build

# Invoke exported circuits and read on-chain ledger state
moonproof contract call counter increment --wallet dev
moonproof contract read counter round
moonproof inspect contract counter
```

For interactive contract exploration or automation scripts across all 9 host languages, launch the REPL or script runner:

```bash title="Shell"
# Interactive REPL wired to your active network, wallet, and deployed contracts
moonproof console --network localdev --wallet dev

# Run a script file (.ts, .js, .py, .go, .rs, .rb, .swift, .cs, .kt) or [scripts.<name>] entry
moonproof run scripts/seed.ts --network localdev --wallet dev
```

## 6. Inspect status & shut down

```bash title="Shell"
# Unified dashboard of contracts, deployments, network health, and wallets
moonproof status

# Stop the local devnet containers
moonproof dev stop
```

## Next steps

- [Circuit Simulator & Invariants](/guides/simulator): add cheatcodes, live ZKIR verification, state diffs, and stateful invariant fuzzing.
- [Testing, Tracing & Coverage](/guides/testing-and-coverage): configure deep IR branch/assert coverage and multi-process test aggregation.
- [Privacy Auditing](/guides/privacy-auditing): enforce `MP001`–`MP005` in CLI, LSP, simulator tests, and GitHub Code Scanning.
- [Circuit & DUST Profiling](/guides/profiling): track Halo2 `k` cliffs and 5D block budgets in CLI and `SimProfiler`.
- [Compact Package Manager](/guides/package-manager): replace vendored `.compact` libraries with SHA-256-locked dependencies.
