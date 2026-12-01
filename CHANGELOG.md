# Changelog

All notable changes to Moonproof will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- **Single-binary CLI (`moonproof`, 32 commands):** Project scaffolding across 8 languages (`init`), Node-free Compact package manager (`pkg`), compilation & multi-target typed codegen (`build`, `codegen`, `watch`), millisecond in-process simulator (`test`, `console`, `run`), offline CI gate (`check`), static & dynamic privacy auditing (`audit`), 5D circuit & DUST profiling (`profile`), formatting & migration (`fmt`, `fixup`), compiler-backed LSP (`lsp`), native MCP server & Agent Skills (`mcp`, `agent`), sans-I/O DAG & incremental contract deployment (`deploy`, `verify`, `contract`), encrypted keystore & wallet management (`wallet`, `faucet`, `network`), local devnet orchestration (`dev`), low-level tx pipeline (`tx`, `inspect`), and local/HTTP proving (`prove`).
- **Ledger 9 & Ledger 8 Isolation (`crates/ledger`):** Dual-generation ledger support (Ledger 9 default, optional `ledger8` feature) enforced by `cargo xtask check-ledger-boundary`.
- **In-Process Compact Runtime & Lifter (`crates/runtime-ir`, `crates/runtime`, `crates/compact-lift`):** WASM-safe IR executor, execution traces (`-vvv`), snapshots, per-branch/per-assert IR coverage (JSON + LCOV), and stock `contract/index.js` lifter verified against upstream `@midnight-ntwrk/compact-runtime`.
- **Privacy Auditing (`MP001`–`MP005`):** Inter-procedural static IR taint analysis (human, JSON, SARIF 2.1.0) plus dynamic runtime transcript auditing.
- **5D Circuit & Block-Budget Profiler:** Exact Halo2 `k`/rows measurement, 85% `k`-cliff warnings, 5D block-budget bottlenecks, DUST deploy fee estimation, and `.moonproof-profile` regression checks.
- **Drop-In Proof Server (`moonproof-server`) & Prover (`crates/prover`):** Midnight HTTP proof-server protocol (`/`, `/health`, `/version`, `/ready`, `/proof-versions`, `/k`, `/check`, `/prove`, `/prove-tx`, `/fetch-params/{k}`, `/api/circuit-info`) with automatic ZSwap/DUST key & SRS resolution and bounded LRU key/ZKIR caches.
- **9-Language SDKs & Bindings:** Rust (`crates/moonproof`), Node/Bun/Browser WASM (`@moonproof/node`, `@moonproof/runtime`), TypeScript `midnight-js` 5 proof providers (`@moonproof/sdk`, `@moonproof/midnight-js-provider`), UniFFI bindings (Python, Go, Kotlin, Swift, C#, Ruby), and Dart/Flutter (`crates/flutter-sdk`).
- **Editor Extensions & AI Agent Stack:** Native VS Code / Cursor (`editors/vscode`) and Zed (`editors/zed`) extensions powered by `moonproof lsp`, zero-Node `moonproof mcp` stdio server, `moonproof agent init`, and a deterministic 9-task 4-arm LLM evaluation suite (`evals/`).
- **Documentation & Distribution:** Rspress v2 developer documentation site (`packages/docs-site`), 6-target GitHub Releases with bundled `@moonproof/node`, `install.sh` / `install.ps1` installers, Homebrew formula (`moonproof.rb`), multi-arch GHCR `moonproof-server` Docker images, and automated publish workflows for npm, crates.io, and FFI registries.
