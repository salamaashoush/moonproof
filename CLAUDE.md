# Moonproof — Development Guide

## Architecture

Rust workspace with multiple crates + npm packages:

- `crates/cli` — `moonproof`: single-binary CLI for the Compact dev workflow (project scaffolding, harness lifecycle, keystore, wallet, faucet, toolchain pinning, layered XDG config, doctor diagnostics). Library + binary; benches and tests reuse internal modules via `moonproof_cli::`.
- `crates/prover` — `moonproof-prover`: ProverEngine with built-in ZSwap/Dust key resolution, wraps Midnight ZKIR v2
- `crates/proof-backend` — `moonproof-backend`: ProverBackend trait, LocalBackend (feature-gated on `local`), RemoteBackend
- `crates/proof-server` — `moonproof-server`: Axum HTTP server on port 6300, 100% Midnight proof-server compatible
- `crates/wallet` — `moonproof-wallet`: HD derivation, BIP44 roles, balancer, addresses, unshielded/shielded/dust sub-wallets, facade orchestrator (transfer/register-dust/swap/sync/submission)
- `crates/runtime` — `moonproof-runtime`: contract deploy/call/maintenance, sync driver, IR-driven executor, providers (indexer/node/proof/wallet)
- `crates/keystore` — Argon2id + AES-256-GCM keystore format + OS-keychain bridges (macOS / Linux / Windows)
- `crates/indexer-client`, `crates/node-client` — GraphQL/RPC clients to the Midnight indexer + node
- `crates/app` — `moonproof-app`: Dioxus desktop/web GUI
- `packages/node-proof` — `@moonproof/node-proof`: NAPI-RS v3 bindings (MoonproofProver class), supports native + WASM
- `packages/sdk` — `@moonproof/sdk`: TypeScript SDK, drop-in replacement for `@midnight-ntwrk/midnight-js-http-client-proof-provider`

## CLI workflow

The `moonproof` binary is the entry point for everything dev-loop. The bash scripts under `scripts/` only cover binding-publish + fixture maintenance now; the local-dev workflow flows through `moonproof dev`:

```bash
moonproof init my-counter            # scaffold project (rust | typescript template)
moonproof dev start                  # bring up node + indexer + proof-server via bollard
moonproof wallet new dev             # encrypted keystore (Argon2id+AES, OS keychain optional)
moonproof faucet --keystore dev      # 50000 NIGHT from genesis seed + auto register-dust
moonproof wallet balance --keystore dev
moonproof wallet transfer <addr> <amount> --keystore dev
moonproof doctor                     # all subsystem diagnostics
moonproof dev stop
```

Layered config: project `moonproof.toml` → user `~/.config/moonproof/config.toml` → built-in defaults. Same schema across layers; project overrides user.

## Key Dependencies

- Midnight ledger crates from `github.com/midnightntwrk/midnight-ledger.git` (branch: main)
- `midnight-zswap` and `midnight-ledger` for built-in key resolution (ZSWAP_EXPECTED_FILES, DUST_EXPECTED_FILES)
- SRS files: downloaded on demand from Midnight S3 bucket, cached locally
- NAPI-RS v3 with `tokio_rt` feature for shared async runtime

## Build Commands

```bash
cargo build                                       # All Rust crates
cargo build -p moonproof-cli                       # CLI binary
cargo build -p moonproof-backend --features local  # With local prover
cargo run -p moonproof-server                      # HTTP proof server
cd packages/node-proof && bun run build          # NAPI native binary
cd packages/node-proof && bun run build:wasm     # WASM build (wasm32-wasip1-threads)
cd packages/sdk && bun run build                   # TypeScript SDK
cargo bench -p moonproof-cli --bench cli_perf      # Performance budget benches
```

## SDK — Drop-in API

The SDK exports factory functions that match the official `@midnight-ntwrk/midnight-js-http-client-proof-provider` API:

```typescript
// Drop-in replacement — just change the import
import { httpClientProofProvider, httpClientProvingProvider } from "@moonproof/sdk";

// Transaction-level (used by deployContract / findDeployedContract)
const proofProvider = httpClientProofProvider(url, zkConfigProvider);

// Circuit-level
const provingProvider = httpClientProvingProvider(url, zkConfigProvider);
```

### Factory functions

| Function | Returns | Description |
|---|---|---|
| `httpClientProvingProvider(url, zkConfigProvider, config?)` | `ProvingProvider` | Circuit-level, drop-in for official |
| `httpClientProofProvider(url, zkConfigProvider, config?)` | `ProofProvider` | Transaction-level, drop-in for official |
| `localProvingProvider(zkConfigProvider?, config?)` | `ProvingProvider` | Native in-process proving |
| `localProofProvider(zkConfigProvider?, config?)` | `ProofProvider` | Native in-process, transaction-level |

### Classes (advanced use)

| Class | Description |
|---|---|
| `HttpProofProvider` | HTTP proving with retry logic, timeout, health/ready checks |
| `LocalProofProvider` | Native proving with SRS pre-fetch, circuit info helpers |
| `FallbackProofProvider` | Tries primary provider, falls back to secondary on failure |
| `createProofProvider(provingProvider)` | Wraps circuit-level `ProvingProvider` into transaction-level `ProofProvider` |

### Two-layer proving architecture

- `ProvingProvider` — circuit-level: `prove()`, `check()` (operates on binary payloads)
- `ProofProvider` — transaction-level: `proveTx()` (used by midnight-js-contracts)
- `createProofProvider()` bridges the two using `CostModel.initialCostModel()` from `@midnight-ntwrk/ledger-v7`

## Built-in Key Resolution

The shared `ProverEngine` (in `crates/prover`) automatically resolves ZSwap and Dust circuit keys:

- `midnight/zswap/spend`, `midnight/zswap/output`, `midnight/zswap/sign`
- `midnight/dust/spend`

Key files are fetched on demand from the Midnight S3 bucket using `MidnightDataProvider` with proper `ZSWAP_EXPECTED_FILES` / `DUST_EXPECTED_FILES` registration (SHA-256 verified).

Resolution order: client-provided key material (via `zkConfigProvider`) takes priority over built-in keys.

This is shared between the proof server and native-proof — both use `ProverEngine::prove_preimage()`.

## Proof Server Endpoints

All endpoints match the official Midnight proof-server binary protocol:

- `POST /prove` — Generate proof (binary `ProofPreimageVersioned` + optional `ProvingKeyMaterial` + optional `Fr`)
- `POST /check` — Check proof preimage (binary `ProofPreimageVersioned` + optional IR)
- `POST /k` — Extract circuit k from ZKIR
- `GET /health` — `{"status":"ok","timestamp":"..."}`
- `GET /version` — Plain text version string
- `GET /ready` — `{"status":"ok","jobsProcessing":0,"jobsPending":0,"jobCapacity":0,"timestamp":"..."}`
- `GET /proof-versions` — `["V2"]`
- `GET /fetch-params/:k` — Pre-fetch SRS for circuit size
- `POST /api/circuit-info` — JSON circuit analysis (extended, not in official)

## Binary Protocol

- Request: tagged serialization with `midnight-serialize` (`"midnight:<tag>:"` prefix)
- `ProofPreimageVersioned` (tag: `"proof-preimage-versioned"`, discriminant `1u8` = V2)
- `ProofVersioned` (tag: `"proof-versioned"`, discriminant `1u8` = V2)
- SDK uses `createProvingPayload`, `createCheckPayload`, `parseCheckResult` from `@midnight-ntwrk/ledger-v7`

## Ledger crates go through `crates/ledger` — never directly

moonproof builds against **two** Midnight ledger generations. They are
separate crate graphs (`midnight-ledger` vs `midnight-ledger-v9`, plus
five siblings that went semver-major between them), and which one a
build targets is a feature on `moonproof-ledger`:

```bash
cargo build --workspace                                  # ledger 8 (default)
cargo build --workspace --features moonproof-cli/ledger9  # ledger 9
```

`moonproof-cli` sits above every crate that needs a generation-specific
`cfg`, and cargo unifies features across the graph, so its `ledger9`
feature retargets the whole workspace. A crate that gains such a `cfg`
must add its own `ledger9 = ["moonproof-ledger/ledger9", ...]` and be
listed in the CLI's.

Ledger 8 is the default because it is the only generation any live
network runs — mainnet, preview and preprod are all on it. Ledger 9 is
release-candidate everywhere.

**Only `crates/ledger` may name a `midnight-*` package.** Everything
else imports from the facade:

```rust
use moonproof_ledger::{ledger, zswap, coin_structure, transient_crypto};
use moonproof_ledger::{base_crypto, serialize, storage, zkir};
use moonproof_ledger::Db;                 // InMemoryDB, spelled once
```

A crate that reaches for `midnight_ledger::…` directly pins itself to
one generation and silently drops out of the other build. Enforced by
`cargo xtask check-ledger-boundary`, which fails on any `midnight-*`
dependency or `midnight_*::` path outside the facade.

Adding a ledger crate: declare it in the root `[workspace.dependencies]`
(twice, `-8` / `-9` suffixed, if the two generations disagree on the
major), wire it into `crates/ledger/Cargo.toml` behind the right
feature, re-export it from `crates/ledger/src/lib.rs`, and add its name
to `LEDGER_CRATES` in `xtask/src/check_ledger_boundary.rs`.

Where the generations differ in *behaviour* rather than in types,
branch on `moonproof_ledger::ERA` (or `HAS_ZKIR_V3`) rather than on a
`cfg`, so both compilations still see the divergence.

## Code Standards

- Fix issues at root cause, no workarounds
- Complete solutions only, no placeholders
- Proper error handling throughout
- Use workspace dependencies when available
- Shared logic goes in `crates/prover`, not duplicated between server and native-proof
- **Never reference RFC numbers, phase numbers, or roadmap stage labels in code, comments, or doc-comments.** RFCs are planning artifacts; code should describe what the code DOES, not which planning bucket it landed in. Cross-reference belongs in PR descriptions and the RFC document itself, not in source files.
- **Audit before deciding.** Before picking an approach for any non-trivial change, grep / read the existing code paths that solve the same or adjacent problem. Never reach for the first bridge that compiles. If the goal is `A → B`, do not bridge `A → C → B` when `A → B` is implementable directly. When the canonical type is named (e.g. `RuntimeValue` is *the* value type), construct it directly — do not route values through `serde_json::Value` or any other intermediate just because the conversion is "easier to type." If you can't articulate the alternatives you considered and why you rejected them, you haven't audited.
