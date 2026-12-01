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

### P0 — Circuit Cost, Block-Budget & DUST Profiler (`moonproof profile`)
- **Status:** Implemented — [RFC 0011](rfcs/0011-circuit-cost-profiler-and-snapshot.md) (`crates/contracts/src/profile.rs`, `crates/cli/src/commands/profile.rs`, `VersionedIr::k_and_rows`)
- **Verified against:** `counter`, `vault`, `extracted_foreign_curves_provable` (real `bytes_written` incremental split), and `../OwlID` (`identity_registry`, `predicate_registry` `attestAgeGte` at 99.8% / 28-row headroom, `trust_registry` 3-tx incremental split).

### P1 — Real Differential Conformance Harness against Upstream `compactc` JS (`@midnight-ntwrk/compact-runtime`)
- **Status:** Implemented — [RFC 0012](rfcs/0012-differential-conformance-harness.md) (`scripts/conformance-worker.mjs`, `crates/compact-lift/tests/upstream_conformance.rs`, `just conformance`)
- **Verified across:** 14 real fixtures (`counter`, `adder`, `caller_probe`, `registry`, `members`, `curve_points`, `schnorr`, `schnorr_gate`, `timelock`, `mint`, `token_deposit`, `vault`, `unshielded_payout`, `predicate_registry`) running 3-way (Upstream `@midnight-ntwrk/compact-runtime@0.21.0` == Fork IR == Lifted IR) in ~0.6s, asserting byte-for-byte `ChargedState`, `input`/`output` `AlignedValue`, `privateTranscriptOutputs`, `publicTranscript` + `popeq` results, `ZswapLocalState`, witness logs, and revert parity.
- **Real bug caught & fixed on first run:** `crates/compact-lift/src/contract.rs::rename_param_refs` previously round-tripped lifted circuit bodies through `serde_json::Value`, silently degrading `RuntimeValue::Bytes` literals (e.g. `new Uint8Array([...])` in `sendShielded`/`evolveNonce`) into hex `RuntimeValue::String` and breaking `vault::withdraw` on lifted IR; replaced with a direct byte-honest in-place AST renamer.

### P2 — Non-Node Compact Package Manager (`moonproof pkg`)
- **Status:** Implemented — [RFC 0013](rfcs/0013-compact-package-manager.md) (`crates/config`, `crates/compactc-runner`, `crates/cli/src/pkg.rs`, `crates/cli/src/commands/pkg.rs`)
- **Capabilities:** `[dependencies]` in `moonproof.toml` supporting `path`, `git` (`tag`/`branch`/`rev`), and Node-free HTTPS `npm` tarballs (with `subdir` support and traversal/symlink rejection), deterministic `moonproof.lock` with canonical tree SHA-256 hashes, global content-addressed cache, `pragma language_version` compatibility checks against `compactc --language-version`, `--locked` / `verify`, and automatic `--compact-path <project>/.moonproof/deps` injection + dependency-aware staleness invalidation in `moonproof-compactc-runner`.
- **Verified against:** real `compactc 0.36.1` compilation of contracts importing `"openzeppelin/security/Gate"` with nested relative imports (`../utils/Helper`) — zero Node.js, zero `node_modules`.

### P3 — Canonical Compact Formatting, Migration & Real Compiler-Backed LSP (`moonproof fmt`, `moonproof fixup`, `moonproof lsp`)
- **Status:** Implemented — [RFC 0017](rfcs/0017-compact-fmt-fixup-and-lsp.md) (`crates/compactc-runner/src/tools.rs`, `crates/lsp/src/{syntax,analysis,server}.rs`, `crates/cli/src/commands/{fmt,lsp}.rs`)
- **Capabilities:**
  - **Native Tool Wrappers:** `resolve_format_compact` / `resolve_fixup_compact` (with fork → base upstream version fallback), `moonproof fmt` (`--check`, `--diff`, `--line-length`, `--stdin`, `--json`, mtime-preserving writes), and `moonproof fixup` (`--check`, `--diff`, `--update-uint-ranges`, automatic `--compact-path <project>/.moonproof/deps`).
  - **Compiler-Backed LSP (`moonproof lsp`):** `tower-lsp-server` stdio server combining `tree-sitter-compact` CST parsing (document symbols, folding, go-to-definition, hover, keywords/stdlib/`moonproof pkg` import completions), debounced `compactc --skip-zk --vscode` diagnostics, **live inline `MP001`–`MP005` static privacy diagnostics**, native `format-compact` formatting, and `.moonproof-profile` `k`/rows/cliff CodeLens & hover annotations.

### P4 — Real IR Execution Tracer (`-vv` / `-vvv` / `--trace`) & Runtime Witness-Exposure Auditor
- **Status:** Implemented — [RFC 0014](rfcs/0014-ir-execution-tracer-and-privacy-audit.md) & [RFC 0016](rfcs/0016-deep-coverage-and-privacy-auditing.md) (`crates/runtime/src/{trace.rs,coverage.rs}`, `crates/runtime/src/ir/interp.rs`, `crates/simulator/src/circuit.rs`, `crates/contracts/src/audit.rs`, `crates/testkit/src/{audit.rs,coverage.rs,chain.rs,project.rs}`, `crates/config/src/{schema.rs,resolver.rs}`, `crates/cli/src/commands/{audit.rs,test.rs}`, `crates/cli/src/js.rs`)
- **Capabilities:**
  - **Execution Tracer:** Zero-cost-when-off `ExecutionTrace` & `TraceLevel` (`Off` / `Calls` / `Full`) directly inside the runtime IR interpreter recording circuit enter/exit, witness calls + observed values, ledger ADT ops + VM op counts, event emissions, cross-contract call hierarchies, and partial traces up to exact `assert` reverts.
  - **Deep IR Coverage (`moonproof test --coverage`):** Zero-cost-when-off `IrCoverageMap` / `IrCoverageCollector` inside `moonproof-runtime` tracking exported & internal helper circuits, `if` branch arms (`then`/`else`), `assert` pass vs. revert counts (retaining revert hits), ledger ADT ops, and event emissions; multi-process merge with backward-compatible JSON, rich summary tables, LCOV (`--coverage-format lcov`), and `--coverage-min <pct>` CI gating.
  - **Static IR Taint & Privacy Auditing (`moonproof audit`):** Inter-procedural fixed-point taint & information-flow analyzer in `moonproof-contracts` over any `RuntimeIr` (fork `runtime-ir.cbor` or stock `contract/index.js` lifted in-memory via `moonproof-compact-lift`), detecting `MP001` (direct witness disclosure), `MP002` (derived witness disclosure), `MP003` (implicit control-flow leaks), `MP004` (weak/constant commitment randomness), and `MP005` (unconstrained witnesses), with human, JSON, and SARIF 2.1.0 outputs plus `[audit]` allowlists in `moonproof.toml`.
  - **Dynamic Multi-Process Privacy Audit (`moonproof test --privacy-audit[=fail|report]`):** Unified `MOONPROOF_AUDIT_OUT` and `MOONPROOF_AUDIT_ALLOW` aggregation across Rust, JS/TS, and FFI test runners writing `privacy-audit.json`.
- **Verified against:** `counter`, `registry`, `timelock`, `vault`, `micro_dao`, `identity_registry`, `simple_merkle_tree`, `caller_proxy` → `caller_probe`, and stock Compact 0.28 contracts.

### P5 — Zero-Docker Local Midnight Devnet (Protocol Architecture Study)
- **Status:** Planned (needs deep protocol RFC 0016 before any code)
- **Why this requires deep research first:** Unlike `kadena-rs` (which owns Chainweb + Pact in-tree), Midnight dApps + wallets depend on TWO heavyweight wire protocols:
  1. `PolkadotNodeClient` (`crates/node-client`): Substrate WebSocket RPC (`subxt`), SCALE runtime metadata, `Midnight::send_mn_transaction(Vec<u8>)` unsigned extrinsics, `author_submitAndWatchExtrinsic`, block headers, and genesis extrinsics.
  2. `IndexerClient` (`crates/indexer-client`): Midnight Indexer v4 — 2,625-line GraphQL schema + 9 `graphql-transport-ws` subscriptions (`blocks`, `transactions`, `contractAction`, `unshieldedTransactions`, `shieldedTransactions`, `dustLedgerEvents`, `block.contractZswapState`, `ledgerParameters`, etc.).
- **Two serious architectural options to benchmark in RFC 0016:**
  - **Option A — Protocol-faithful in-process devnet over `moonproof-simulator`:** Minimal Substrate WS server (serving static SCALE metadata for `pallet_midnight` + `author_submitAndWatchExtrinsic`) + real `async-graphql` Indexer v4 server backed by `Simulator` + SQLite + embedded `moonproof-server`.
  - **Option B — Native (Docker-free) process orchestrator:** Download & run native `midnight-node` + `midnight-indexer` (standalone SQLite mode, which upstream already ships in Rust!) + `moonproof-server` directly as managed child processes with instant snapshot/reset via SQLite directory cloning.

### P6 — Sans-I/O Deploy Engine, Atomic Journal & CLI Structural Cleanup
- **Status:** Implemented — [RFC 0015](rfcs/0015-sans-io-deploy-engine-and-cli-refactor.md) (`crates/config/src/{paths.rs,resolver.rs}`, `crates/session/src/{deployments.rs,deploy.rs}`, `crates/cli/src/commands/deploy.rs`, `crates/cli/src/commands/contract/call.rs`, and CLI commands)
- **Capabilities:** Pure sans-I/O `DeployMachine` in `moonproof-session` over the single canonical `.moonproof/deployments/<network>.toml` with crash-safe atomic temp-file + `sync_all` + `rename` writes, transitive dependency-failure gating (failed `A` cleanly blocks dependents `B` → `C`), dust-retry budgeting, wallet resync scheduling, and `--resume` / `--force` reconciliation; `crates/cli/src/commands/deploy.rs` reduced from 1,702 lines to ~600-line I/O shell; `--wait` wired through `NodeClientMidnightProvider::with_wait_stage` in both `deploy` and `contract call`; canonical `ResolvedConfig::project_root()` and `moonproof_config::paths::{contract_output_dir, locate_runtime_ir}` deduplicating 15+ CLI copy-pastes.

### P7 — Real Browser Playground (Zero Mocks)
- **Status:** Planned (depends on P3 + WASM compilation story; needs RFC 0019)
- **Real architectural constraints:** `compactc` is a native Chez Scheme binary (not WASM). A real Midnight browser playground must:
  1. Execute **real** compiled `runtime-ir.cbor` via `@moonproof/node` browser WASM (`ContractChain` simulator) + `@moonproof/runtime` WASM — zero hardcoded JS contract switches.
  2. Use real `moonproof-keystore` + `moonproof-wallet` WASM inside an isolated Wallet Web Worker with Rust-enforced network guardrails (mainnet permanently refused, testnet opt-in).
  3. Solve `.compact` compilation honestly (either a lightweight remote/local `moonproof compile-server` endpoint running pinned `compactc --skip-zk` + `format-compact`, or precompiled IR bundles with live TypeScript witness/test editing).
  4. Use a real code editor (CodeMirror 6 + `tree-sitter-compact` or `@barqjs/arc`) with real schema-driven `CallForm` generated directly from `RuntimeIrHandle` descriptors.

### P8 — Agentic Midnight Platform (`moonproof mcp`, `moonproof agent init`) & Deterministic LLM Eval Suite (`evals/`)
- **Status:** Implemented — [RFC 0018](rfcs/0018-agentic-mcp-skills-and-llm-evals.md) (`crates/compactc-runner/src/remediation.rs`, `crates/mcp/`, `crates/cli/src/commands/{mcp,agent}.rs`, `evals/`)
- **Capabilities:**
  - **Deterministic Error Enrichment:** Structured `RemediationHint`s for common `compactc` errors and all `MP001`–`MP005` privacy rules.
  - **Native Rust MCP Server (`moonproof mcp`):** Zero-Node JSON-RPC 2.0 stdio server (`2025-03-26` / `2024-11-05`) exposing 6 atomic tools (`compact_check`, `compact_inspect`, `compact_docs`, `compact_fmt_fixup`, `compact_test`, `compact_profile`) and 4 resources.
  - **Portable Agent Scaffolding (`moonproof agent init`):** Emits concise `AGENTS.md`, merges `.mcp.json`, writes 3 progressive-disclosure `.agents/skills/*/SKILL.md` bundles, plus optional `--claude` (`CLAUDE.md`) and `--cursor` (`.cursor/rules/compact.mdc`).
  - **Deterministic 4-Arm LLM Eval Harness (`evals/`):** Zero-LLM-as-a-judge benchmark across `baseline`, `moonproof-cli`, `moonproof-skills`, and `moonproof-full` grading `compile_pass`, real `ContractChain` `functional_pass`, `MP001`–`MP005` `privacy_pass`, and ZKIR `k`/rows `budget_pass` (`secure_pass@1`) with pluggable `anthropic`, `openai`, `claude-cli`, `reference`, and `starter` runners + `evals/report.py` Markdown aggregator. Verified 0/7 starter pass and 7/7 reference `secure_pass`.
