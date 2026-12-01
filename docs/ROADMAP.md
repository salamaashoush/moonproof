# Moonproof Roadmap & Technical Milestones

Tracked, research-first log of shipped framework capabilities and remaining roadmap items for Midnight.

**Engineering rule:** No mock RPC servers, no hardcoded simulator previews, no invented cost heuristics, and no duplicate ownership across crates. Every shipped capability is documented directly in [`packages/docs-site/`](../packages/docs-site/docs/index.md).

---

## Shipped Capabilities (Verified in Tree)

| Capability | Primary Crates / Directories | Documentation |
|---|---|---|
| **9-language deduplicated codegen** + cross-language identifier clash detection | `crates/codegen-core`, `crates/codegen`, `crates/codegen-build` | [SDK Guides](../packages/docs-site/docs/sdks/rust.md) |
| **Strict runtime & ledger boundaries** + WASM gzip budget (< 800 KB) + NAPI/WASM parity | `xtask/`, `crates/ledger`, `packages/runtime`, `packages/node` | [Architecture](../packages/docs-site/docs/reference/architecture.md), [`BINARY_SIZE.md`](BINARY_SIZE.md) |
| **Circuit cost, block-budget & DUST profiler** (`moonproof profile`) | `crates/contracts/src/profile.rs`, `crates/cli/src/commands/profile.rs` | [Profiling Guide](../packages/docs-site/docs/guides/profiling.md) |
| **Differential conformance harness** (Upstream `@midnight-ntwrk/compact-runtime` == Fork IR == Lifted IR across 14 fixtures) | `crates/compact-lift`, `scripts/conformance-worker.mjs`, `just conformance` | [Architecture](../packages/docs-site/docs/reference/architecture.md) |
| **Non-Node Compact package manager** (`moonproof pkg`) | `crates/config`, `crates/compactc-runner`, `crates/cli/src/commands/pkg.rs` | [Package Manager Guide](../packages/docs-site/docs/guides/package-manager.md) |
| **Canonical formatting, migration & compiler-backed LSP** (`moonproof fmt`, `fixup`, `lsp`) + **VS Code & Zed extensions** | `crates/compactc-runner`, `crates/lsp`, `editors/{vscode,zed}` | [Editor & LSP Guide](../packages/docs-site/docs/guides/editor-and-lsp.md) |
| **IR execution tracer (`--trace`), deep coverage (`--coverage`), and static/dynamic privacy auditing (`MP001`–`MP005`)** | `crates/runtime`, `crates/contracts/src/audit.rs`, `crates/testkit`, `crates/cli/src/commands/{audit,test}.rs` | [Testing & Coverage](../packages/docs-site/docs/guides/testing-and-coverage.md), [Privacy Auditing](../packages/docs-site/docs/guides/privacy-auditing.md) |
| **Sans-I/O deploy engine & crash-safe atomic journal** (`moonproof deploy`) | `crates/session`, `crates/config`, `crates/cli/src/commands/deploy.rs` | [Deployment & Contracts](../packages/docs-site/docs/guides/deployment-and-contracts.md) |
| **Agentic Midnight platform** (`moonproof mcp`, `moonproof agent init`, error remediation) & **4-arm 9-task LLM eval suite** (55.6% → 100.0% `secure_pass@1`) | `crates/mcp`, `crates/compactc-runner/src/remediation.rs`, `evals/` | [AI Agents, MCP & Evals](../packages/docs-site/docs/reference/ai-agents.md), [`evals/README.md`](../evals/README.md) |
| **Production Fat-LTO & PGO build workflow** + unified workspace gate (`just ready`) | `Cargo.toml`, `scripts/pgo-build.sh`, `justfile` | [`RULES.md`](RULES.md) |

---

## Remaining Roadmap

### 1. Zero-Docker Local Midnight Devnet
Midnight dApps and wallets depend on both Substrate WebSocket RPC (`PolkadotNodeClient`) and Indexer v4 GraphQL + 9 `graphql-transport-ws` subscriptions. Two candidate architectures remain to evaluate:
- **Option A — In-process devnet over `moonproof-simulator`:** Minimal Substrate WS server (`pallet_midnight`) + `async-graphql` Indexer v4 server backed by `Simulator` + SQLite + embedded `moonproof-server`.
- **Option B — Native process orchestrator:** Download and supervise native `midnight-node` + `midnight-indexer` (SQLite standalone mode) + `moonproof-server` with instant SQLite snapshot/reset.

### 2. Real Browser Playground (Zero Mocks)
- Execute real compiled `runtime-ir.cbor` via `@moonproof/node` browser WASM (`ContractChain` simulator) and `@moonproof/runtime` WASM.
- Run `moonproof-keystore` + `moonproof-wallet` inside an isolated Wallet Web Worker with Rust-enforced network guardrails (mainnet permanently refused, testnet opt-in).
- Pair a real editor (`CodeMirror 6` + `tree-sitter-compact`) with schema-driven circuit call forms from `RuntimeIrHandle` and either a lightweight `moonproof compile-server` endpoint or precompiled IR bundles.

### 3. Ledger & Distribution Follow-Ups
- **Publish `compactc` `0.36.1-runtime-ir.1` fork release** and publish `@moonproof/node` / `@moonproof/runtime` / `@moonproof/sdk` packages to npm with prebuilt NAPI platform binaries.
- **Blockfrost mainnet/preprod network presets** with configurable `project_id` support in `moonproof.toml`.
- **Single-binary dual Ledger 8 / Ledger 9 runtime dispatch** for reading pre-fork Ledger 8 history without recompiling with `--features moonproof-cli/ledger8`.
