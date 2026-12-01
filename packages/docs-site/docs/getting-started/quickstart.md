# 60-Second Quickstart

Go from zero to a compiled, tested, privacy-audited, profiled, and deployed Midnight Compact contract in under a minute.

## 1. Scaffold a new project

Pick any of the 8 supported project languages (`rust`, `typescript`, `python`, `go`, `kotlin`, `swift`, `csharp`, `ruby`):

```bash
moonproof init my-counter --language rust
cd my-counter
```

Every scaffolded project includes:
- `moonproof.toml` — clean declarative config using built-in network presets
- `contracts/counter.compact` — starter Compact contract
- Simulator and sandbox integration tests wired to your language's native test runner
- `README.md` — workflow reference
- `AGENTS.md` — structured agentic engineering guide with `--json` verification loops

## 2. Build contracts & generate typed bindings

```bash
moonproof build
```

This runs three stages automatically:
1. Compiles every contract in `[contracts.*]` with pinned `compactc` (injecting `COMPACT_PATH` for `[dependencies]`).
2. Emits strongly typed bindings for every target in `[[codegen.targets]]`.
3. Builds your native host project (pass `--no-cargo` to skip the trailing `cargo build` step when iterating on Rust contracts).

## 3. Run simulator tests with coverage & privacy auditing

No Docker, no network, no waiting for proofs — simulator tests finish in milliseconds:

```bash
# Fast simulator test run
moonproof test

# With deep Compact IR coverage + dynamic privacy leak detection
moonproof test --coverage --privacy-audit=fail

# With full IR execution traces (circuit frames, witnesses, ledger ops, reverts)
moonproof test -vvv
```

## 4. Run the offline quality & cost gates

```bash
# Single-command CI gate: config validation + contract DAG + static privacy audit (MP001–MP005)
moonproof check

# Profile Halo2 k/rows, 85% k-cliff headroom, 5D block budget, and DUST deploy fees
moonproof profile
```

`moonproof profile` writes a `.moonproof-profile` baseline. Commit it and run `moonproof profile --check` in CI to catch constraint or block-budget regressions automatically.

## 5. Deploy to a local Midnight devnet

```bash
# Start local node + indexer + proof server
moonproof dev start

# Create an encrypted keystore wallet and fund it from genesis (auto-registers DUST)
moonproof wallet new dev
moonproof faucet --wallet dev

# Preview the DAG deployment plan, then deploy
moonproof deploy --plan
moonproof deploy

# Call circuits and read ledger state directly from the CLI
moonproof contract call counter increment --wallet dev
moonproof contract read counter round
moonproof inspect contract counter
```

## 6. Inspect project status & clean up

```bash
# Unified dashboard of contracts, deployments, network health, and wallets
moonproof status

# Stop the local devnet when done
moonproof dev stop
```

## Next steps

- Learn every section of [`moonproof.toml`](/guides/configuration)
- Dive into [Testing, Tracing & Deep IR Coverage](/guides/testing-and-coverage)
- Set up [Static & Dynamic Privacy Auditing](/guides/privacy-auditing)
- Replace vendored `.compact` files with [the Compact Package Manager](/guides/package-manager)
