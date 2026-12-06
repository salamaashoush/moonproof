# Moonproof — Development Guide

The instructions for every agent harness (`CLAUDE.md` and `GEMINI.md`
import this file). Read `docs/RULES.md` first: its rules are
non-negotiable. Then "Where the work stands" at the end of this file.

## Architecture

Rust workspace with multiple crates + npm packages:

- `crates/cli` — `moonproof`: single-binary CLI (32 commands: project scaffolding, Compact package manager, build/codegen/test/check/audit/profile/fmt/fixup/lsp/mcp/agent, deploy/verify/contract, harness lifecycle, keystore, wallet, faucet, toolchain pinning, layered XDG config, doctor diagnostics). Library + binary; benches and tests reuse internal modules via `moonproof_cli::`.
- `crates/ledger` — `moonproof-ledger`: sole workspace crate allowed to import `midnight-*` crates (ledger 9); enforced by `cargo xtask check-ledger-boundary`.
- `crates/prover` — `moonproof-prover`: ProverEngine with built-in ZSwap/Dust key resolution, wraps Midnight ZKIR v2/v3
- `crates/proof-backend` — `moonproof-backend`: ProverBackend trait, LocalBackend (feature-gated on `local`), RemoteBackend
- `crates/proof-server` — `moonproof-server`: Axum HTTP server on port 6300, 100% Midnight proof-server compatible
- `crates/wallet` — `moonproof-wallet`: HD derivation, BIP44 roles, balancer, addresses, unshielded/shielded/dust sub-wallets, facade orchestrator (transfer/register-dust/swap/sync/submission)
- `crates/compact-lift`, `crates/ir`, `crates/vm`, `crates/compactc-runner` — the contract pipeline (see below): lifter, MoonIr, MoonVM, and the `compactc`/`format-compact`/`fixup-compact` runner + error remediation
- `crates/conformance` — `moonproof-conformance` (unpublished): `cargo xtask compact-corpus` runs the official Compact corpus through MoonVM against compact-runtime; `cargo xtask fixtures` regenerates every contract fixture
- `crates/contracts`, `crates/simulator`, `crates/session` — deploy/call pipelines, static `MP001`–`MP005` privacy auditor, 5D circuit/DUST profiler, offline simulator, atomic deployment journals, sans-I/O `DeployMachine`
- `crates/lsp`, `crates/mcp` — compiler-backed Compact LSP (`tower-lsp-server` + `tree-sitter-compact`) and native JSON-RPC 2.0 MCP server (`moonproof mcp`) + Agent Skills (`moonproof agent init`)
- `crates/keystore` — Argon2id + AES-256-GCM keystore format + OS-keychain bridges (macOS / Linux / Windows)
- `crates/indexer-client`, `crates/node-client` — GraphQL/WebSocket clients to the Midnight indexer + Substrate RPC node client
- `crates/codegen-core`, `crates/codegen`, `crates/ffi`, `crates/flutter-sdk` — 9-language deduplicated codegen, UniFFI bindings (Python, Go, Kotlin, Swift, C#, Ruby), and Flutter/Dart SDK
- `packages/node` — `@moonproof/node`: the one NAPI-RS v3 addon for Node and Bun (chains and contracts, session, wallet, prover, indexer, `moonproof/test` fixtures); native, and the chain API in browsers through its `backend-wasm` build (`bun run build:wasm`, wasm-bindgen)
- `packages/vm` — `@moonproof/vm`: the contract runtime generated code imports, and nothing else; NAPI + wasm-bindgen
- `packages/sdk` — `@moonproof/sdk`: TypeScript SDK, drop-in replacement for `@midnightntwrk/midnight-js-http-client-proof-provider` (midnight-js 6)
- `packages/docs-site` — Rspress v2 developer documentation site (`bun run docs:generate && bun run docs:check && bun run docs:build`)
- `editors/vscode`, `editors/zed`, `evals/` — Native VS Code & Zed Compact extensions and deterministic 4-arm LLM evaluation suite

## Contract pipeline vocabulary

One name per thing; use these and no others.

```
.compact ──official compactc──▶ contract/index.js + compiler/contract-info.json
         ──lifter (crates/compact-lift)──▶ MoonIr, stored as contract.mpir
         ──MoonVM (crates/vm)──▶ results, transcripts, ledger state (via the ledger VM)
MoonIr ──ZKIR compiler (crates/zkir-compiler)──▶ ZKIR v3
```

- **MoonIr**: the contract IR, type `moonproof_ir::MoonIr` (`crates/ir`, crate `moonproof-ir`). The in-memory value is `moon_ir`.
- **`contract.mpir`**: MoonIr encoded as CBOR, one per contract output directory, always at its root. Bytes, paths, hashes and constants of it are `mpir` (`MPIR`, `mpir_sha256`, `ensure_mpir`).
- **Lifter**: `moonproof-compact-lift`, the only producer of MoonIr. moonproof uses only the official compactc; there is no compiler fork.
- **MoonVM**: the executor, type `moonproof_vm::MoonVm` (`crates/vm`, crate `moonproof-vm`, npm `@moonproof/vm`). One interpreter (`crates/vm/src/ir/interp.rs`) runs every circuit, traced or not; `cargo xtask compact-corpus` checks it against the official compact-runtime.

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

`packages/sdk` plugs Moonproof proving into midnight-js 6; `src/index.ts` lists the exports. Three rules hold it to upstream's seams:

- Payload helpers, `Transaction` and `CostModel` come from `@midnightntwrk/midnight-js-protocol/v9`, the same ledger copy midnight-js decodes with. A second copy of `@midnightntwrk/ledger-v9` would hand midnight-js objects of a foreign class.
- `createProofProvider` builds on `createProofProviderFromHandlers` with `v8: undefined`, so it serves ledger 9 only and a per-call `proveTx` timeout reaches every circuit; `createProofProviderFromProvingProviders` (and `createLedger9ProofProvider` over it) refuses timeouts.
- Keys resolve through `keyMaterialResolver`, a `ZKConfigRegistry` over the caller's `ZKConfigProvider`s. Integrity and fetch failures propagate; only absence becomes "no keys".

## Contract key locations

A contract call's preimage names its keys `contract:<address hex>/<circuit>?vk=<sha256 of the tagged deployed verifier key>`, the midnight-js grammar. Rust (`crates/contracts/src/key_location.rs`) and the SDK both resolve by matching the verifier key, never by circuit name alone; a bare circuit id is refused. `midnight/...` locations are built-ins the prover resolves itself.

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

moonproof builds against ledger 9, which every live network has run
since the November 2026 hard fork; the network rejects ledger-8
transactions. There is one generation and no ledger feature.

**Only `crates/ledger` may name a `midnight-*` package.** Everything
else imports from the facade, which re-exports the upstream crates
under names without a version:

```rust
use moonproof_ledger::{ledger, zswap, coin_structure, transient_crypto};
use moonproof_ledger::{base_crypto, serialize, storage, zkir_v3};
use moonproof_ledger::Db;                 // InMemoryDB, spelled once
```

That keeps a ledger upgrade (ledger 10 is already in release candidates
upstream) a change to the facade and the root pins, not to every
caller. Enforced by `cargo xtask check-ledger-boundary`, which fails on
any `midnight-*` dependency or `midnight_*::` path outside the facade.

Call upstream APIs directly through the facade. The facade's own
helpers exist only where upstream has no equivalent: the
verifier-key slot helpers (a transient-crypto 3 key lives in an
operation's `v3` slot, which the maintenance enums call `V4`), the raw
signature helpers, and `foreign_curve`.

Ledger 9 still carries the older proof stack: the built-in zswap and
dust circuits are ZKIR v2 (minor 0) with transient-crypto 2.x keys, and
contracts whose key sits in the `v2` slot still verify. So the prover
keeps the `zkir_v2` / `transient_crypto_old` path beside `zkir_v3`.

History before the fork (mainnet before 6 Nov 2026, preprod below block
3,348,434) is ledger-8 encoded and unreadable here. Dust sync starts at
the fork; shielded sync stops with `WalletError::PreForkHistory`.

Adding a ledger crate: declare it in the root `[workspace.dependencies]`,
add it to `crates/ledger/Cargo.toml`, re-export it from
`crates/ledger/src/lib.rs`, and add its name to `LEDGER_CRATES` in
`xtask/src/check_ledger_boundary.rs`.

## Code Standards

- Fix issues at root cause, no workarounds
- Complete solutions only, no placeholders
- Proper error handling throughout
- Use workspace dependencies when available
- Shared logic goes in `crates/prover`, not duplicated between server and `packages/node`
- **One version of everything; no compatibility.** Nothing is released and nobody depends on an older shape: there is one MoonIr schema (`SCHEMA_VERSION`), one `contract.mpir` encoding, one config schema, one API. Change formats, fields, names and signatures in place, then update every caller, fixture and test to the new shape (`cargo xtask fixtures`). A test that pins an old shape or "backward compatibility" is wrong: rewrite it to assert today's behaviour without asking. No migrations, aliases, version branches, deprecated paths or "v1/v2" anything.
- **Never reference RFC numbers, phase numbers, or roadmap stage labels in code, comments, or doc-comments.** RFCs are planning artifacts; code should describe what the code DOES, not which planning bucket it landed in. Cross-reference belongs in PR descriptions and the RFC document itself, not in source files.
- **Audit before deciding.** Before picking an approach for any non-trivial change, grep / read the existing code paths that solve the same or adjacent problem. Never reach for the first bridge that compiles. If the goal is `A → B`, do not bridge `A → C → B` when `A → B` is implementable directly. When the canonical type is named (e.g. `RuntimeValue` is *the* value type), construct it directly — do not route values through `serde_json::Value` or any other intermediate just because the conversion is "easier to type." If you can't articulate the alternatives you considered and why you rejected them, you haven't audited.

## Working here

These rules come from the project's owner and hold in every harness.

- The goal is a better Midnight ecosystem: a better API and one toolset
  across languages (Rust core, NAPI, wasm, FFI, CLI) that misses nothing
  a developer can build with midnight-js, the wallet SDK or the other
  Midnight libraries. New capability lands in the Rust core first, so
  every binding gets it; drop-in compatibility is kept only at the seams
  where users plug moonproof into midnight-js (the proof provider).
- Fix what you find in the same pass, including what you did not cause;
  a found problem reported as "pre-existing" is unfinished work. Ask the
  owner only for big decisions (forking an upstream crate, a second
  binding layer, deleting the owner's files). Dependencies stay at their
  latest releases; a pin carries a comment saying what breaks without it.
- Tests: one Rust core owns test semantics (chains, isolation, accounts,
  deploys, coverage, assertions, in `moonproof-testkit`); each language
  runs it through its own native runner (bun:test and Node for
  TypeScript, cargo test, pytest, Go's testing). Verify every TypeScript
  change under both Bun and Node.
- Generated UniFFI bindings under `bindings/ffi` are gitignored; fix
  their generation in `scripts/generate-ffi-packages.sh` or the publish
  workflows.
- Back up before anything that can destroy work (rebase, reset, checkout
  over changes, clean, `rm`): commit, or `git branch backup-<date>`.
  Stash is not a backup; `git stash drop` is the owner's call alone.
- Commit as each piece passes, on the working branch (`ledger9-only`
  today), staging whole files with explicit paths (`git commit --
  <paths>`) when other agents share the tree: a conventional prefix, a
  subject under 72 characters, a blank line, and about 50 words naming
  the mechanism, what it broke and what now stops it. Lint the message
  with `python3 ~/.claude/mylint.py --commit <file>` where that script
  exists. Commits carry no AI attribution and no emoji. Commit in sibling
  repositories the work touches too (`../barq`, `../kadena-rs`).
- Outward actions wait for the owner's explicit request: pushing,
  tagging, releasing, publishing packages or crates, GitHub issues and
  pull requests.
- Planning metadata (phases, milestones, RFC numbers, status tables)
  lives only in `docs/rfcs/` and `docs/handover/`; the tree describes
  what the code does today.
- Third-party sources are cloned to `~/Workspace/vendor/<repo>`.
- Done means verified: `just ready` on the final state, judged by exit
  codes, plus running the thing the change affects (the CLI command, the
  dev harness, the playground).

## Where the work stands

- `docs/handover/` holds the hand-over notes; the newest one says what
  was done last, what is open and what is left running.
- `docs/ROADMAP.md` lists what is shipped and the remaining roadmap.
