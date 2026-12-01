# Installation & Toolchain

Moonproof ships as a single self-contained native binary with zero Node.js runtime requirement.

## Install the `moonproof` CLI

Each release archive bundles `moonproof`, `moonproof-server`, and the companion `@moonproof/node` native addon under `<prefix>/lib/moonproof/node/` so TypeScript/JavaScript tests, scripts, and the interactive console work out of the box without any extra npm setup.

### Option 1: macOS & Linux installer

Verifies the archive against `SHA256SUMS.txt` (and `minisign` when available or `--require-signature` is passed) before extracting:

```bash
curl -sSfL https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh | sh
```

### Option 2: Windows (PowerShell)

Downloads the `x86_64` or `arm64` Windows zip, verifies its SHA-256 checksum, extracts `moonproof.exe`, `moonproof-server.exe`, and the bundled Node addon, and updates your user `PATH`:

```powershell
irm https://github.com/salamaashoush/moonproof/releases/latest/download/install.ps1 | iex
```

### Option 3: Homebrew (macOS & Linux)

Each GitHub Release attaches a ready-to-install `moonproof.rb` formula:

```bash
brew install https://github.com/salamaashoush/moonproof/releases/latest/download/moonproof.rb
```

### Option 4: Build from source (Rust)

```bash
git clone https://github.com/salamaashoush/moonproof.git
cd moonproof
cargo install --path crates/cli --locked
```

### Standalone proof server (Docker / GHCR)

Multi-arch (`linux/amd64`, `linux/arm64`) images for the HTTP proof server are published on every release:

```bash
docker run -p 6300:6300 ghcr.io/salamaashoush/moonproof-server:latest
```

Verify the installation:

```bash
moonproof --version
```

## Install & pin `compactc`

Moonproof manages pinned `compactc` toolchains directly — no manual downloads or PATH juggling:

```bash
# List available / installed compiler versions
moonproof toolchain list

# Install a specific compactc version (upstream or runtime-ir fork)
moonproof toolchain install 0.36.1-runtime-ir.1

# Activate a version globally (or pin per-project in moonproof.toml)
moonproof toolchain use 0.36.1-runtime-ir.1
```

To pin a compiler version declaratively for your entire team and CI, add `[toolchain]` to `moonproof.toml`:

```toml
[toolchain]
compactc = "0.36.1-runtime-ir.1"
ir_source = "auto" # "auto" | "fork" | "lift"
```

### `ir_source` modes

| Mode | Behavior |
| --- | --- |
| `auto` (default) | Uses `runtime-ir.cbor` emitted by the `runtime-ir` fork of `compactc` when present; transparently lifts stock `contract/index.js` in memory via `moonproof-compact-lift` otherwise. |
| `fork` | Requires `runtime-ir.cbor` (fails if missing). |
| `lift` | Always lifts stock `contract/index.js` directly into `RuntimeIr` in memory. |

Both fork IR and lifted stock IR are verified byte-for-byte against upstream `@midnight-ntwrk/compact-runtime` by Moonproof's 3-way differential conformance suite.

## Verify your environment

Run `moonproof doctor` to check your binary, pinned `compactc`, Docker daemon (only needed for `moonproof dev` / `--integration` sandbox tests), OS keychain, layered configuration, and host language toolchains:

```bash
moonproof doctor
# Or machine-readable JSON for CI:
moonproof doctor --json
```

## Shell completions

Generate shell completions for `bash`, `zsh`, `fish`, `powershell`, or `elvish`:

```bash
# Zsh example
moonproof completions zsh > "${fpath[1]}/_moonproof"

# Bash example
moonproof completions bash > ~/.local/share/bash-completion/completions/moonproof

# Fish example
moonproof completions fish > ~/.config/fish/completions/moonproof.fish
```

## Optional prerequisites

- **Docker** — Only required if you run the local devnet (`moonproof dev start`) or sandbox integration tests (`moonproof test --integration`). In-process simulator tests, coverage, static/dynamic privacy auditing, profiling, and package management require **no Docker**.
- **SRS parameters** — Downloaded and cached automatically on demand when generating proofs (`moonproof prove fetch-params 14` can pre-warm a given `k` offline).
- **`cargo-llvm-cov`** — Optional for Rust projects if you want Rust line coverage alongside Moonproof's built-in Compact IR coverage.
