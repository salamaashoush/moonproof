# Moonproof Ecosystem Roadmap & Feature Wishlist

Tracked, research-first backlog of high-value framework capabilities for Midnight.

**Engineering rule:** Every non-trivial feature starts with upstream/codebase research and a written RFC under `docs/rfcs/` before any implementation code lands. No mock RPC servers, no hardcoded simulator previews, no invented cost heuristics, and no duplicate ownership across crates.

---

## Completed Foundation (Verified in Tree)

| Item | Commits / Location | Notes |
|---|---|---|
| 9-language deduplicated codegen + cross-language identifier clash detection | `d93b353`, `636bd2a` (`crates/codegen-core/src/names.rs`) | Central `validate_binding_names` across Rust, TS, Python, Swift, Kotlin, Go, C#, Ruby, Dart. |
| Strict runtime vs. toolchain dependency boundary + WASM gzip budget + NAPI/WASM parity suite | `547f6ed` (`xtask/src/check_runtime_boundary.rs`, `packages/runtime/__test__/parity.test.ts`, `[profile.wasm]`) | Enforced by `cargo xtask check-runtime-boundary` (721 KB gzipped < 800 KB budget). |
| Production Fat-LTO & PGO build workflow | `fbce2af` (`[profile.production]`, `scripts/pgo-build.sh`) | Profile-guided optimization for `moonproof` CLI and `moonproof-server`. |
| Unified workspace gate & strict lints | `justfile` (`just ready`), `Cargo.toml` (`perf = "deny"`, `dbg_macro = "deny"`, `todo = "deny"`) | Runs fmt, clippy (`-D warnings`), tests, ledger/runtime/secret boundary gates. |

---

## Prioritized Wishlist

### P0 — Circuit Cost, Block-Budget & DUST Profiler (`moonproof snapshot` / `moonproof profile`)
- **Status:** Research complete — [RFC 0011](rfcs/0011-circuit-cost-profiler-and-snapshot.md) (Draft, ready for review)
- **Why it is #1:** Midnight's biggest production footgun is silent circuit bloat (especially when importing OpenZeppelin Compact modules): crossing a Halo2 `2^k` cliff doubles proving latency and RAM on client devices, and exceeding Midnight's 5-dimensional `SyntheticCost` per-tx share (`NORMAL_TRANSACTION_SHARE_PPM`) causes node rejection at deploy time unless split into incremental maintenance passes. Nothing in the Midnight ecosystem gives developers a Foundry-grade `snapshot` backed by the **real** Midnight ledger cost model.
- **Real primitives already in Moonproof:** `VersionedIr::{k, rows, major}` (ZKIR v2 + v3), `.zkir` instruction histograms, `moonproof_contracts::{measure_deploy_tx, plan_deploy, TransactionBudget}`, `tx.cost(&params, true)` (`SyntheticCost`), and `tx.fees_with_margin(&params, FEE_BLOCKS_MARGIN)` against `INITIAL_PARAMETERS` (offline deterministic CI) or live network `LedgerParameters`.

### P1 — Real Differential Conformance Harness against Upstream `compactc` JS (`@midnight-ntwrk/compact-runtime`)
- **Status:** Planned (needs RFC 0012)
- **Why it matters:** Moonproof's IR executor (`crates/runtime`) and stock-output lifter (`crates/compact-lift`) must agree **byte-for-byte** with upstream `compactc`-emitted `contract/index.js` running on `@midnight-ntwrk/compact-runtime`. Any divergence in field arithmetic, alignment padding, Merkle updates, or zswap transcripts breaks real proofs on chain.
- **Research prerequisites:**
  - Pin exact `@midnight-ntwrk/compact-runtime` version matching `compactc 0.36.1` (`runtime 0.21.0`).
  - Design a persistent Node/Bun worker protocol that loads upstream `contract/index.js`, constructs real `CircuitContext` / `ContractState` / `QueryContext` from the same initial state bytes, executes randomized sequences + scripted witnesses, and returns canonical `nextContractStateBytes`, `result`, `publicTranscript`, `privateTranscriptOutputs`, and revert diagnostics for byte-level diffing against `IrExecutable`.
  - Exercise across all 15+ fixtures in `crates/test-fixtures/contracts/` (including `curve_points`, `members`, `predicate_registry`, `token_deposit`, `unshielded_payout`, `adder_caller`).

### P2 — Non-Node Compact Package Manager (`moonproof pkg`)
- **Status:** Planned (needs RFC 0013)
- **Why it matters:** OpenZeppelin Compact contracts (`@openzeppelin/compact-contracts`) currently require Node/yarn and brittle relative paths like `import "./node_modules/@openzeppelin/compact-contracts/access/Ownable" prefix Ownable_;` — breaking pure Rust, Swift, Go, Python, Kotlin, C#, Ruby, and Dart projects.
- **Verified upstream facts:** `compactc.bin --help` confirms native `--compact-path <colon/semicolon list>` and `COMPACT_PATH` support (searching relative to the importing file first, then left-to-right across `COMPACT_PATH`), and `fixup-compact` supports the exact same `--compact-path`.
- **Research prerequisites:**
  - Audit `@openzeppelin/compact-contracts` actual npm tarball & git repository layout (how its internal relative `import`s resolve when placed on `COMPACT_PATH`!).
  - Define `pragma language_version` compatibility checks against `compactc --language-version`.
  - Design `moonproof.toml` `[dependencies]` + deterministic `moonproof.lock` (SHA-256 content hashes, git/npm-tarball/path sources, offline cache) + `COMPACT_PATH` injection in `moonproof-compactc-runner`.

### P3 — Canonical Compact Formatting, Migration & Real Compiler-Backed LSP (`moonproof fmt`, `moonproof fixup`, `moonproof lsp`)
- **Status:** Planned (needs RFC 0014)
- **Verified upstream facts:** Official Compact toolchains (`~/.compact/versions/<ver>/<triple>/`) ALREADY ship native `format-compact` (`--line-length <n>`, `--vscode`) and `fixup-compact` (`--update-Uint-ranges`, `--compact-path`), AND `compactc --skip-zk --vscode` emits single-line VS Code-formatted compiler diagnostics! Furthermore, upstream maintains `tree-sitter-compact` / `compact-tree-sitter`.
- **Research prerequisites:**
  - Never build a toy regex formatter or regex-only LSP.
  - Design `moonproof fmt` / `moonproof fixup` as first-class wrappers around the active pinned `format-compact` / `fixup-compact` binaries in `moonproof-compactc-runner` (adding `--check` for CI and automatic `--compact-path` forwarding).
  - Design `moonproof lsp` combining official `tree-sitter-compact` grammar (for accurate syntax trees, symbols, folding, semantic tokens, hover) + debounced `compactc --skip-zk --vscode` for real type/disclosure/constraint diagnostics + `format-compact` for formatting + CodeLens running `moonproof test` / `moonproof snapshot`.

### P4 — Real IR Execution Tracer (`-vvv`) & Runtime Witness-Exposure / `disclose` Auditor
- **Status:** Planned (needs RFC 0015)
- **Verified codebase facts:** Moonproof already has `CallOutcome::exposes(&Secret)` in `crates/testkit/src/expect.rs` (checking whether secret bytes appear in on-chain public data). Meanwhile, Compact enforces explicit `disclose(...)` at compile time, and community tools (*Nightshade*, *Tell*) analyze implicit disclosure leaks.
- **Research prerequisites:**
  - Inspect how `compactc 0.36.1` lowers `disclose(...)`, `witness` calls, and conditional branches into `runtime-ir.cbor` across real fixtures (`registry`, `vault`, `predicate_registry`, `members`).
  - Design a zero-cost-when-off trace sink directly inside `crates/runtime/src/ir/interp.rs` emitting real circuit calls, cross-contract hops, witness inputs/outputs, VM ledger ops, and exact revert sites.
  - Combine static IR flow analysis (distinguishing explicit `disclose()` vs implicit control-flow leaks) with **runtime witness-byte exposure auditing** (automatically feeding every witness return value into `testkit::expect::exposes(&public_transcript_bytes, ...)` during `moonproof test`).

### P5 — Zero-Docker Local Midnight Devnet (Protocol Architecture Study)
- **Status:** Planned (needs deep protocol RFC 0016 before any code)
- **Why this requires deep research first:** Unlike `kadena-rs` (which owns Chainweb + Pact in-tree), Midnight dApps + wallets depend on TWO heavyweight wire protocols:
  1. `PolkadotNodeClient` (`crates/node-client`): Substrate WebSocket RPC (`subxt`), SCALE runtime metadata, `Midnight::send_mn_transaction(Vec<u8>)` unsigned extrinsics, `author_submitAndWatchExtrinsic`, block headers, and genesis extrinsics.
  2. `IndexerClient` (`crates/indexer-client`): Midnight Indexer v4 — 2,625-line GraphQL schema + 9 `graphql-transport-ws` subscriptions (`blocks`, `transactions`, `contractAction`, `unshieldedTransactions`, `shieldedTransactions`, `dustLedgerEvents`, `block.contractZswapState`, `ledgerParameters`, etc.).
- **Two serious architectural options to benchmark in RFC 0016:**
  - **Option A — Protocol-faithful in-process devnet over `moonproof-simulator`:** Minimal Substrate WS server (serving static SCALE metadata for `pallet_midnight` + `author_submitAndWatchExtrinsic`) + real `async-graphql` Indexer v4 server backed by `Simulator` + SQLite + embedded `moonproof-server`.
  - **Option B — Native (Docker-free) process orchestrator:** Download & run native `midnight-node` + `midnight-indexer` (standalone SQLite mode, which upstream already ships in Rust!) + `moonproof-server` directly as managed child processes with instant snapshot/reset via SQLite directory cloning.

### P6 — Sans-I/O Deploy Engine Refactor (Single Unified Journal)
- **Status:** Planned (needs RFC 0017)
- **Why:** `crates/cli/src/commands/deploy.rs` (1,700 lines) currently intertwines CLI I/O, wallet sync, and reconciliation. Refactoring it into a pure sans-I/O state machine inside `crates/session` over the **single existing** `.moonproof/deployments/<network>.toml` journal/cache (with atomic temp-file + rename persistence for crash safety, NOT a second `.journal.jsonl` format) makes multi-contract deploy planning, dependency failure gating, dust retry, and `--resume` 100% unit-testable and reusable from `moonproof run` scripts.

### P7 — Real Browser Playground (Zero Mocks)
- **Status:** Planned (depends on P3 + WASM compilation story; needs RFC 0018)
- **Real architectural constraints:** `compactc` is a native Chez Scheme binary (not WASM). A real Midnight browser playground must:
  1. Execute **real** compiled `runtime-ir.cbor` via `@moonproof/node` browser WASM (`ContractChain` simulator) + `@moonproof/runtime` WASM — zero hardcoded JS contract switches.
  2. Use real `moonproof-keystore` + `moonproof-wallet` WASM inside an isolated Wallet Web Worker with Rust-enforced network guardrails (mainnet permanently refused, testnet opt-in).
  3. Solve `.compact` compilation honestly (either a lightweight remote/local `moonproof compile-server` endpoint running pinned `compactc --skip-zk` + `format-compact`, or precompiled IR bundles with live TypeScript witness/test editing).
  4. Use a real code editor (CodeMirror 6 + `tree-sitter-compact` or `@barqjs/arc`) with real schema-driven `CallForm` generated directly from `RuntimeIrHandle` descriptors.
