# Moonproof — Development Guide

## Architecture

Rust workspace with multiple crates + npm packages:

- `crates/cli` — `moonproof`: single-binary CLI (32 commands: project scaffolding, Compact package manager, build/codegen/test/check/audit/profile/fmt/fixup/lsp/mcp/agent, deploy/verify/contract, harness lifecycle, keystore, wallet, faucet, toolchain pinning, layered XDG config, doctor diagnostics). Library + binary; benches and tests reuse internal modules via `moonproof_cli::`.
- `crates/ledger` — `moonproof-ledger`: sole workspace crate allowed to import `midnight-*` crates (Ledger 9 default, optional `ledger8` feature); enforced by `cargo xtask check-ledger-boundary`.
- `crates/prover` — `moonproof-prover`: ProverEngine with built-in ZSwap/Dust key resolution, wraps Midnight ZKIR v2/v3
- `crates/proof-backend` — `moonproof-backend`: ProverBackend trait, LocalBackend (feature-gated on `local`), RemoteBackend
- `crates/proof-server` — `moonproof-server`: Axum HTTP server on port 6300, 100% Midnight proof-server compatible
- `crates/wallet` — `moonproof-wallet`: HD derivation, BIP44 roles, balancer, addresses, unshielded/shielded/dust sub-wallets, facade orchestrator (transfer/register-dust/swap/sync/submission)
- `crates/runtime-ir`, `crates/runtime`, `crates/compact-lift`, `crates/compactc-runner` — Compact IR model, zero-cost-when-off tracer & coverage, WASM-safe interpreter, stock `contract/index.js` lifter, and pinned `compactc`/`format-compact`/`fixup-compact` runner + error remediation
- `crates/contracts`, `crates/simulator`, `crates/session` — deploy/call pipelines, static `MP001`–`MP005` privacy auditor, 5D circuit/DUST profiler, offline simulator, atomic deployment journals, sans-I/O `DeployMachine`
- `crates/lsp`, `crates/mcp` — compiler-backed Compact LSP (`tower-lsp-server` + `tree-sitter-compact`) and native JSON-RPC 2.0 MCP server (`moonproof mcp`) + Agent Skills (`moonproof agent init`)
- `crates/keystore` — Argon2id + AES-256-GCM keystore format + OS-keychain bridges (macOS / Linux / Windows)
- `crates/indexer-client`, `crates/node-client` — GraphQL/WebSocket clients to the Midnight indexer + Substrate RPC node client
- `crates/codegen-core`, `crates/codegen`, `crates/ffi`, `crates/flutter-sdk` — 9-language deduplicated codegen, UniFFI bindings (Python, Go, Kotlin, Swift, C#, Ruby), and Flutter/Dart SDK
- `packages/node` — `@moonproof/node`: the one NAPI-RS v3 addon for Node and Bun (chains and contracts, session, wallet, prover, indexer, `moonproof/test` fixtures); native, and the chain API in browsers through its `backend-wasm` build (`bun run build:wasm`, wasm-bindgen)
- `packages/runtime` — `@moonproof/runtime`: the contract runtime generated code imports, and nothing else; NAPI + wasm-bindgen
- `packages/sdk` — `@moonproof/sdk`: TypeScript SDK, drop-in replacement for `@midnightntwrk/midnight-js-http-client-proof-provider` (midnight-js 5)
- `packages/docs-site` — Rspress v2 developer documentation site (`bun run docs:generate && bun run docs:check && bun run docs:build`)
- `editors/vscode`, `editors/zed`, `evals/` — Native VS Code & Zed Compact extensions and deterministic 4-arm LLM evaluation suite

## CLI workflow

The `moonproof` binary is the entry point for everything dev-loop. The bash scripts under `scripts/` only cover binding-publish + fixture maintenance now; the local-dev workflow flows through `moonproof dev`:

```bash
moonproof init my-counter            # scaffold project (rust | typescript template)
moonproof dev start                  # bring up node + indexer + proof-server via bollard
moonproof wallet new dev             # encrypted keystore (Argon2id+AES, OS keychain optional)
moonproof faucet --wallet dev      # 50000 NIGHT from genesis seed + auto register-dust
moonproof wallet balance --wallet dev
moonproof wallet transfer <addr> <amount> --wallet dev
moonproof doctor                     # all subsystem diagnostics
moonproof dev stop
```

Layered config: project `moonproof.toml` → user `~/.config/moonproof/config.toml` → built-in defaults. Same schema across layers; project overrides user.

## Key Dependencies

- Midnight ledger crates from crates.io, pinned exactly (`=x.y.z`) to the ledger release and the midnight-node build they ship with; see the ledger section below
- `midnight-zswap` and `midnight-ledger` for built-in key resolution (ZSWAP_EXPECTED_FILES, DUST_EXPECTED_FILES)
- SRS files: downloaded on demand from Midnight S3 bucket, cached locally
- NAPI-RS v3 with `tokio_rt` feature for shared async runtime

## Build Commands

```bash
cargo build                                       # All Rust crates
cargo build -p moonproof-cli                       # CLI binary
cargo build -p moonproof-backend --features local  # With local prover
cargo run -p moonproof-server                      # HTTP proof server
cd packages/node && bun run build                # NAPI addon
cd packages/node && bun run build:wasm           # browser build (wasm-bindgen, needs `rustup component add llvm-tools`)
cd packages/sdk && bun run build                   # TypeScript SDK
cargo bench -p moonproof-cli --bench cli_perf      # Performance budget benches
```

## SDK — plugging into midnight-js

`packages/sdk` plugs Moonproof proving into midnight-js 5; `src/index.ts` lists the exports. Three rules hold it to upstream's seams:

- Payload helpers, `Transaction` and `CostModel` come from `@midnightntwrk/midnight-js-protocol/v9`, the same ledger copy midnight-js decodes with. A second copy of `@midnightntwrk/ledger-v9` would hand midnight-js objects of a foreign class.
- `createProofProvider` builds on `createProofProviderFromHandlers` (`v8` + `v9`), so one circuit-level provider serves both eras and a per-call `proveTx` timeout reaches every circuit; `createProofProviderFromProvingProviders` refuses timeouts.
- Keys resolve through `keyMaterialResolver`, a `ZKConfigRegistry` over the caller's `ZKConfigProvider`s. Integrity and fetch failures propagate; only absence becomes "no keys".

## Contract key locations

On ledger 9 a contract call's preimage names its keys `contract:<address hex>/<circuit>?vk=<sha256 of the tagged deployed verifier key>`, the midnight-js 5 grammar. Rust (`crates/contracts/src/key_location.rs`) and the SDK both resolve by matching the verifier key, never by circuit name alone; the ledger-8 build keeps bare circuit ids. `midnight/...` locations are built-ins the prover resolves itself.

## Built-in Key Resolution

The shared `ProverEngine` (in `crates/prover`) automatically resolves ZSwap and Dust circuit keys:

- `midnight/zswap/spend`, `midnight/zswap/output`, `midnight/zswap/sign`
- `midnight/dust/spend`

Key files are fetched on demand from the Midnight S3 bucket using `MidnightDataProvider` with proper `ZSWAP_EXPECTED_FILES` / `DUST_EXPECTED_FILES` registration (SHA-256 verified).

Resolution order: client-provided key material (via `zkConfigProvider`) takes priority over built-in keys.

This is shared between the proof server and `@moonproof/node`; both use `ProverEngine::prove_preimage()`.

## Proof Server Endpoints

All endpoints match the official Midnight proof-server binary protocol:

- `GET /` — Root health probe (`200 OK`)
- `POST /prove` — Generate proof (binary `ProofPreimageVersioned` + optional `ProvingKeyMaterial` + optional `Fr`)
- `POST /prove-tx` — Prove an unproven Midnight transaction payload end-to-end
- `POST /check` — Check proof preimage (binary `ProofPreimageVersioned` + optional IR; a built-in's IR is resolved when absent)
- `POST /k` — Extract circuit k from ZKIR
- `GET /health` — `{"status":"ok","timestamp":"..."}`
- `GET /version` — Plain text version string
- `GET /ready` — `{"status":"ok","jobsProcessing":0,"jobsPending":0,"jobCapacity":0,"timestamp":"..."}`
- `GET /proof-versions` — `["V2"]`
- `GET /fetch-params/{k}` — Pre-fetch SRS for circuit size
- `POST /api/circuit-info` — JSON circuit analysis (extended, not in official)

## Binary Protocol

- Request: tagged serialization with `midnight-serialize` (`"midnight:<tag>:"` prefix)
- `ProofPreimageVersioned` (tag: `"proof-preimage-versioned"`, discriminant `1u8` = V2)
- `ProofVersioned` (tag: `"proof-versioned"`, discriminant `1u8` = V2)
- SDK uses `createProvingPayload`, `createCheckPayload`, `parseCheckResult` from `@midnightntwrk/midnight-js-protocol/v9`

## Ledger crates go through `crates/ledger` — never directly

moonproof builds against **two** Midnight ledger generations. They are
separate crate graphs (`midnight-ledger` vs `midnight-ledger-v9`, plus
five siblings that went semver-major between them, `midnight-storage`
among them), and which one a build targets is a feature on
`moonproof-ledger`:

```bash
cargo build --workspace                                  # ledger 9 (default)
cargo build --workspace --features moonproof-cli/ledger8  # ledger 8
```

`moonproof-cli` sits above every crate that needs a generation-specific
`cfg`, and cargo unifies features across the graph, so its `ledger8`
feature retargets the whole workspace. `ledger8` wins when both are on,
because a default can never be switched off from below. A crate that
gains such a `cfg` must add its own `ledger8 = ["moonproof-ledger/ledger8", ...]`
and be listed in the CLI's.

Ledger 9 is the default because every live network has run it since the
November 2026 hard fork (mainnet 6 Nov, preview relaunched 7 Nov,
preprod 9 Nov); ledger 8 transactions are rejected. Ledger 8 stays for
reading pre-fork history on mainnet and preprod.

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
`cfg`, so both compilations still see the divergence. In a `cfg`, spell
ledger 9 as `not(feature = "ledger8")`.

## Code Standards

- Fix issues at root cause, no workarounds
- Complete solutions only, no placeholders
- Proper error handling throughout
- Use workspace dependencies when available
- Shared logic goes in `crates/prover`, not duplicated between server and `packages/node`
- **Never reference RFC numbers, phase numbers, or roadmap stage labels in code, comments, or doc-comments.** RFCs are planning artifacts; code should describe what the code DOES, not which planning bucket it landed in. Cross-reference belongs in PR descriptions and the RFC document itself, not in source files.
- **Audit before deciding.** Before picking an approach for any non-trivial change, grep / read the existing code paths that solve the same or adjacent problem. Never reach for the first bridge that compiles. If the goal is `A → B`, do not bridge `A → C → B` when `A → B` is implementable directly. When the canonical type is named (e.g. `RuntimeValue` is *the* value type), construct it directly — do not route values through `serde_json::Value` or any other intermediate just because the conversion is "easier to type." If you can't articulate the alternatives you considered and why you rejected them, you haven't audited.
