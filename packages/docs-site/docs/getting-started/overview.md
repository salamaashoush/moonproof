---
title: Overview
description: Native Rust developer framework, register bytecode VM, direct ZKIR v3.2 compiler, Foundry-grade simulator, privacy auditor, 5D profiler, and 9-language SDK for Midnight.
---

# Overview

Moonproof is an independent Rust developer framework and zero-knowledge toolchain for the [Midnight](https://midnight.network) blockchain. A single native binary (`moonproof`) and shared Rust runtime engine cover the entire Compact contract lifecycle from scaffolding and millisecond simulation to privacy auditing, circuit profiling, package management, deployment, and local or HTTP proving.

Every layer above the core engine, including the CLI, LSP, MCP server, Foundry-grade simulator, browser playground, and 9-language SDK bindings, delegates to the same Rust execution and verification stack with zero Node.js runtime requirement.

## Choose your path

Pick the workflow that matches how your team builds on Midnight:

| If you are... | Start here | What you get |
| --- | --- | --- |
| **Writing Compact contracts** | [60-Second Quickstart](/getting-started/quickstart) | Scaffold a project, compile `contract.mpir`, run millisecond simulator tests, audit privacy (`MP001`–`MP005`), and profile Halo2 `k` budgets. |
| **Testing & fuzzing contract state** | [Foundry-Grade Simulator](/guides/foundry-simulator) | In-process `SimWorld`, live ZKIR constraint checking, cheatcodes, state diffs, snapshots, and stateful invariant fuzzing with delta shrinking. |
| **Building a backend or app SDK** | [Multi-Language SDKs](/sdks/overview) | Typed contract bindings and shared simulator/client engines for Rust, TypeScript, Python, Go, Kotlin, Swift, C#, Ruby, and [Dart/Flutter](/sdks/dart-flutter). |
| **Shipping a web or mobile dApp** | [Wallets, Faucet & Networks](/guides/wallets-and-networks) | Universal CAIP-372 wallet discovery (`@moonproof/wallet`), Shadow DOM connect modal (`@moonproof/wallet-ui`), React hooks (`@moonproof/react`), and Flutter wallet support. |
| **Running CI security & cost gates** | [Privacy Auditing](/guides/privacy-auditing) & [Profiling](/guides/profiling) | Static + dynamic privacy leak checks (`MP001`–`MP005`, SARIF 2.1.0), 85% `k`-cliff warnings, 5D block-budget checks, and `.moonproof-profile` regression gates. |
| **Working with AI coding agents** | [AI Agents & MCP](/reference/ai-agents) | Native stdio JSON-RPC 2.0 MCP server (`moonproof mcp`), Compact Agent Skills (`moonproof agent init`), deterministic `--json` output, and `/llms.txt`. |

## What ships in Moonproof

| Component | Crate / package / command | Purpose |
| --- | --- | --- |
| **Native CLI (32 commands)** | `moonproof` (`crates/cli`) | Single binary covering `init`, `pkg`, `build`, `codegen`, `watch`, `test`, `check`, `audit`, `profile`, `fmt`, `fixup`, `lsp`, `mcp`, `agent`, `deploy`, `verify`, `contract`, `wallet`, `faucet`, `network`, `dev`, `console`, `run`, `tx`, `inspect`, `prove`, `toolchain`, `config`, `doctor`, `status`, `completions`, and `version`. |
| **MoonVM Bytecode Executor** | `moonproof-runtime` (`crates/runtime`) | Lazy flat register-slot bytecode compiler (`bytecode.rs`) over `MoonIr` delivering **19x faster reads** and **7.6x faster constructors** with automatic AST fallback and bit-identical Ledger 9 equivalence. |
| **Direct `MoonIr` to ZKIR v3.2 Compiler** | `moonproof-zkir-compiler` (`crates/zkir-compiler`) | Compiles `MoonIr` directly to Midnight ZKIR v3.2 with **16/16 Compact fixture parity**, static `Fold`/`Map` unrolling, SSA constant folding/CSE, Rayon parallel compilation, and Halo2 `k`-reducing optimizations. |
| **Foundry-Grade Simulator** | `moonproof-simulator`, `moonproof-testkit` | In-process `SimWorld` with live ZKIR constraint verification, cheatcodes (`prank`, `warp`, snapshots), ledger state diffs, 5D `SimProfiler`, and stateful invariant fuzzing with automatic counterexample shrinking. See [Foundry-Grade Simulator](/guides/foundry-simulator). |
| **Privacy Auditor (`MP001`–`MP005`)** | `moonproof-privacy-audit` (`crates/privacy-audit`) | Zero-ledger inter-procedural static taint analyzer (human, JSON, SARIF 2.1.0) plus dynamic runtime transcript leak checking across CLI, LSP, browser playground, and all 9 SDK languages. |
| **5D Circuit & DUST Profiler** | `moonproof profile` + `SimProfiler` | Exact Halo2 `k`/row analysis, 85% `k`-cliff headroom alerts, 5D per-transaction block budget checks, DUST fee estimates, `.moonproof-profile` CI diffs, and live simulator profiling. |
| **Compact Package Manager** | `moonproof pkg` | Node-free dependency manager (`path`, `git`, HTTPS `npm` tarballs) with canonical SHA-256 `moonproof.lock`, pragma checks, and automatic `COMPACT_PATH` wiring. |
| **Native Prover & Proof Server** | `moonproof-prover`, `moonproof prove serve` | Local Halo2/ZKIR proving engine and drop-in Midnight HTTP proof server (11 protocol routes) with automatic ZSwap/DUST key and SRS caching. |
| **Sans-I/O Deployer** | `moonproof deploy` (`crates/contracts`) | Dependency-ordered deployment machine with `@wallet` and `@contract:<name>` sentinels, crash-safe atomic journals, `--resume`, and automatic incremental verifier-key maintenance passes. |
| **9-Language SDKs** | `moonproof` (Rust), `@moonproof/*` (TS/Node/WASM), UniFFI, FRB | Typed contract codegen and shared simulator/client APIs for Rust, TypeScript/JS, Python, Go, Kotlin, Swift, C#, Ruby, and [Dart/Flutter](/sdks/dart-flutter). |
| **Web Playground & Universal Wallet Stack** | `playground-wasm`, `@moonproof/{wallet,wallet-ui,react,extension}` | In-browser Ledger 9 simulation, LSP, privacy audit, profiling, and codegen alongside headless CAIP-372 wallet discovery, Shadow DOM modal UI, React hooks, and a zero-key Chrome MV3 companion extension. |

## Core design principles

- **One declarative manifest (`moonproof.toml`):** Networks, named accounts, contract dependency graphs, constructor sentinels, codegen targets, Compact dependencies, test defaults, toolchain pins, and privacy audit allowlists live in one schema-validated file.
- **Fast local iteration:** Execute `contract.mpir` (or lifted stock `contract/index.js`) in-process in milliseconds without Docker or full proof generation, then opt into live ZKIR verification when validating constraints.
- **Strict verification boundaries:** Automated CI checks enforce ledger isolation (`crates/ledger`), runtime/WASM dependency hygiene, secret redaction, and 3-way differential conformance across 16 real Compact contract fixtures.
- **Structured automation by default:** Global `--json` works on every subcommand with valid JSON on `stdout` and logs on `stderr`, paired with `AGENTS.md` playbooks in every scaffolded project.

## Where to go next

- [Install Moonproof & pin `compactc`](/getting-started/installation) — install the CLI, proof server, and pinned Compact toolchains.
- [60-Second Quickstart](/getting-started/quickstart) — scaffold, build, test, audit, profile, and deploy a contract end to end.
- [Configuration (`moonproof.toml`)](/guides/configuration) — review every manifest section and validation rule.
- [Architecture & Conformance](/reference/architecture) — inspect the MoonVM pipeline, ZKIR v3.2 compiler, FFI bridges, and conformance suite.
