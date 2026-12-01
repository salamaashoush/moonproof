# Overview

Moonproof is an independent, community-built Rust developer framework and zero-knowledge toolchain for the [Midnight](https://midnight.network) blockchain.

It provides a single native binary (`moonproof`) and a unified multi-language runtime that cover the entire Compact contract lifecycle — from project scaffolding and millisecond simulation to static/dynamic privacy auditing, cost profiling, package management, incremental deployment, and local/HTTP proof generation.

## Why Moonproof?

Building production Compact contracts on Midnight typically means juggling Node.js wrapper scripts, Docker stacks for every unit test, hand-copied library files, opaque `k`-cliff surprises, and manual privacy reviews. Moonproof replaces that sprawl with one cohesive, declarative toolkit:

- **Single declarative manifest (`moonproof.toml`):** Networks, named accounts, contracts, constructor dependencies, codegen targets, Compact library dependencies, test defaults, toolchain pins, and privacy audit rules live in one schema-validated file.
- **Fast feedback loops:** Run Compact IR directly in-process in milliseconds (zero Docker, zero proving) with full `-vvv` execution traces, snapshots, time manipulation, and cross-contract calls.
- **Built-in security & cost gates:** Catch witness privacy leaks (`MP001`–`MP005`), untested `assert` reverts, and Halo2 `k`-cliff or 5D block-budget overflows before submitting a single transaction.
- **Polyglot by design:** Write your host application or test suite in Rust, TypeScript (Bun/Node/Browser WASM), Python, Go, Kotlin, Swift, C#, Ruby, or Dart/Flutter — all backed by the same Rust runtime engine.
- **Agent- & CI-friendly:** Global `--json` works on every subcommand, stdout carries strictly structured output while logs go to stderr, and every scaffolded project ships with an `AGENTS.md` verification playbook.

## What Moonproof includes

| Component | Description |
| --- | --- |
| **`moonproof` CLI** | Single-binary toolchain (32 commands) covering `init`, `pkg`, `build`, `codegen`, `watch`, `test`, `check`, `audit`, `profile`, `fmt`, `fixup`, `lsp`, `mcp`, `agent`, `deploy`, `verify`, `contract`, `wallet`, `faucet`, `network`, `dev`, `console`, `run`, `tx`, `inspect`, `prove`, `toolchain`, `config`, `doctor`, `status`, `completions`, and `version`. |
| **Editor, LSP & Agentic Stack** | Compiler-backed `moonproof lsp` (plus VS Code & Zed extensions), native JSON-RPC 2.0 `moonproof mcp` server, `moonproof agent init` Compact skills, and deterministic error remediation. |
| **In-Process Simulator** | Native Rust Compact IR interpreter supporting both fork `runtime-ir.cbor` and lifted stock `contract/index.js` artifacts with 3-way differential conformance against upstream `@midnight-ntwrk/compact-runtime`. |
| **Privacy Auditor** | Inter-procedural static taint analyzer (`MP001`–`MP005`, human/JSON/SARIF 2.1.0) paired with dynamic runtime transcript inspection. |
| **Circuit & DUST Profiler** | Real ZKIR `k`/row analysis, 85% `k`-cliff warnings, 5D block-budget accounting, DUST fee estimates, and `.moonproof-profile` regression diffing. |
| **Compact Package Manager** | Node-free dependency manager (`path`, `git`, HTTPS `npm` tarballs) with canonical SHA-256 `moonproof.lock` and automatic `COMPACT_PATH` wiring. |
| **Sans-I/O Deployer** | Dependency-ordered deployment machine with `@wallet` / `@contract:<name>` sentinels, crash-safe atomic journals, `--resume`, and automatic incremental VK maintenance passes. |
| **Prover & Proof Server** | Native Rust prover (`moonproof-prover`) and drop-in Midnight HTTP proof server (`moonproof prove serve`) with automatic ZSwap/Dust key and SRS resolution. |
| **Multi-Language SDKs** | Single-crate `moonproof` Rust SDK, `@moonproof/sdk` / `@moonproof/node` / `@moonproof/runtime` for JS/TS/WASM, and UniFFI packages for Python, Go, Kotlin, Swift, C#, and Ruby plus Dart/Flutter codegen. |

## Next steps

- [Install Moonproof & pin `compactc`](/getting-started/installation)
- [Follow the 60-Second Quickstart](/getting-started/quickstart)
- [Explore the `moonproof.toml` schema](/guides/configuration)
