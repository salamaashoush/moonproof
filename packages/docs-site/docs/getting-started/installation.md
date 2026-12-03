---
title: Installation & Toolchain
description: Install the single-binary moonproof CLI, standalone HTTP proof server, wallet server, and pinned compactc toolchains with automatic contract.mpir and lifted MoonIr support.
---

# Installation & Toolchain

Moonproof installs as a self-contained native binary (`moonproof`) with zero Node.js runtime requirement. Every release archive bundles `moonproof`, `moonproof-server`, `moonproof-wallet-server` (also exposed via `moonproof wallet serve`), and the companion `@moonproof/node` native addon under `<prefix>/lib/moonproof/node/` so TypeScript tests, scripts, and the interactive console work without extra npm setup.

## Install the `moonproof` CLI

### Option 1: macOS & Linux installer

Downloads the platform archive, verifies `SHA256SUMS.txt` (and `minisign` signatures when available or when `--require-signature` is passed), and installs into `~/.local/bin` or your configured prefix:

```bash title="Shell"
curl -sSfL https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh | sh
```

### Option 2: Windows (PowerShell)

Downloads the `x86_64` or `arm64` archive, verifies its SHA-256 checksum, extracts `moonproof.exe`, `moonproof-server.exe`, `moonproof-wallet-server.exe`, and the bundled Node addon, and updates your user `PATH`:

```powershell title="PowerShell"
irm https://github.com/salamaashoush/moonproof/releases/latest/download/install.ps1 | iex
```

### Option 3: Homebrew (macOS & Linux)

Install directly from the release formula attached to each GitHub Release:

```bash title="Shell"
brew install https://github.com/salamaashoush/moonproof/releases/latest/download/moonproof.rb
```

### Option 4: Build from source (Rust)

```bash title="Shell"
git clone https://github.com/salamaashoush/moonproof.git
cd moonproof
cargo install --path crates/cli --locked
```

### Standalone proof server & wallet server

Multi-arch (`linux/amd64`, `linux/arm64`) containers for the native HTTP proof server are published on every release, and both servers can also be launched straight from the `moonproof` binary:

```bash title="Shell"
# Run the published proof server container
docker run -p 6300:6300 ghcr.io/salamaashoush/moonproof-server:latest

# Or start the proof server or headless wallet server directly from the CLI
moonproof prove serve --bind 0.0.0.0:6300
moonproof wallet serve --bind 127.0.0.1:8787
```

Confirm the CLI binary is on your `PATH`:

```bash title="Shell"
moonproof --version
```

## Install & pin `compactc`

Moonproof downloads, verifies, and switches pinned `compactc` compiler toolchains directly without manual archive unpacking or `PATH` edits. Installations use the official `~/.compact/versions/<version>/<triple>/compactc` layout (respecting `$COMPACT_DIR` when set), so toolchains installed by `moonproof toolchain` stay compatible with upstream Compact tooling.

```bash title="Shell"
# List locally installed compiler versions under ~/.compact/versions/ ($COMPACT_DIR)
moonproof toolchain list

# Install the latest upstream compiler, a pinned upstream semver, or the contract.mpir fork
moonproof toolchain install latest
moonproof toolchain install 0.36.1-runtime-ir.1

# Override release source, install from a custom archive URL, or force reinstall
moonproof toolchain install latest --source upstream
moonproof toolchain install latest --source fork --force
moonproof toolchain install 0.36.1 --from-url https://example.com/compactc-0.36.1.tar.gz

# Activate globally (or pin per-project in moonproof.toml)
moonproof toolchain use 0.36.1-runtime-ir.1

# Re-verify every locally installed compactc binary against its recorded pin
moonproof toolchain verify
```

Set `GITHUB_TOKEN` in CI environments to avoid GitHub API rate limits when resolving `latest` or fetching release metadata during `moonproof toolchain install`.

Pin a compiler version declaratively in `moonproof.toml` (where `0.36.1-runtime-ir.1` is the upstream release tag suffix for the `contract.mpir`-emitting `compactc` fork) so every developer and CI runner compiles identically:

```toml title="moonproof.toml"
[toolchain]
compactc = "0.36.1-runtime-ir.1"
ir_source = "auto" # "auto" | "fork" | "lift"
```

### How `ir_source` resolves `MoonIr`

Moonproof executes and audits contracts using its portable `MoonIr` (schema v3) representation, loaded either from a pre-emitted `contract.mpir` artifact or by lifting stock `compactc` output in memory:

| Mode | Artifact source | Behavior |
| --- | --- | --- |
| `auto` (default) | `contract.mpir` or `contract/index.js` | Loads `contract.mpir` directly when emitted by a `MoonIr`-enabled `compactc` build; otherwise lifts stock `contract/index.js` into `MoonIr` in memory via `moonproof-compact-lift`. |
| `fork` | `contract.mpir` only | Requires `contract.mpir` on disk and fails fast if the artifact is missing. |
| `lift` | `contract/index.js` only | Always parses and lifts stock `contract/index.js` JavaScript output into `MoonIr` in memory. |

:::info
Both direct `contract.mpir` artifacts and lifted stock `contract/index.js` artifacts are validated byte-for-byte against upstream `@midnight-ntwrk/compact-runtime` across Moonproof's 16-fixture 3-way differential conformance suite.
:::

## Verify your environment

Run `moonproof doctor` to check the CLI binary, active `compactc` installation, Docker daemon, OS keychain access, layered configuration, and detected host language toolchains:

```bash title="Shell"
moonproof doctor

# Run deep diagnostics on a specific subsystem (harness | keychain | toolchain | languages | all)
moonproof doctor --deep all
moonproof doctor --deep toolchain

# Treat warnings as failures in CI
moonproof doctor --fail-on-warn

# Machine-readable JSON report for CI diagnostics
moonproof doctor --json
```

## Shell completions

Generate completion scripts for `bash`, `zsh`, `fish`, `powershell`, or `elvish`:

```bash title="Shell"
# Zsh
moonproof completions zsh > "${fpath[1]}/_moonproof"

# Bash
moonproof completions bash > ~/.local/share/bash-completion/completions/moonproof

# Fish
moonproof completions fish > ~/.config/fish/completions/moonproof.fish
```

## Optional prerequisites & SRS cache

- **Docker:** Required only for the local devnet (`moonproof dev start`) and sandbox integration tests (`moonproof test --integration`). In-process simulation, invariant fuzzing, deep IR coverage, privacy auditing, profiling, and package management require zero Docker containers.
- **Halo2 SRS parameters (`$MIDNIGHT_PP`):** Fetched and cached on demand under `$MIDNIGHT_PP` (defaulting to `$XDG_CACHE_HOME/midnight/zk-params` or `~/.cache/midnight/zk-params`, and `%LOCALAPPDATA%\midnight\zk-params` on Windows). Pre-warm all circuit sizes in a project with `moonproof prove warm`, which walks every `[contracts.*]` `zkir/*.zkir` file, deduplicates by `k`, and parallel-fetches each SRS file, or pre-fetch a single exponent with `moonproof prove fetch-params 14`.
- **`cargo-llvm-cov`:** Optional for Rust projects that combine Rust line coverage with Moonproof's built-in Compact IR coverage.

## Next steps

- [Follow the 60-Second Quickstart](/getting-started/quickstart) to compile, test, audit, profile, and deploy a sample contract.
- [Configure `moonproof.toml`](/guides/configuration) for multi-contract dependency graphs and CI defaults.
