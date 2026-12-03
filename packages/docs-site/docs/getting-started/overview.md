---
title: Overview
description: Native Rust developer framework, register bytecode VM, direct ZKIR v3.2 compiler, universal wallet stack, browser playground IDE, circuit simulator, privacy auditor, 5D profiler, and 9-language SDK for Midnight.
---

# Overview

Moonproof is an independent Rust developer framework and zero-knowledge toolchain for the [Midnight](https://midnight.network) blockchain. A single native binary (`moonproof`) and shared Rust runtime engine cover the entire Compact contract lifecycle from browser prototyping and millisecond simulation to privacy auditing, circuit profiling, package management, deployment, wallet infrastructure, and high-throughput proving.

Every layer above the core engine, including the CLI, LSP, MCP server, circuit simulator, browser playground IDE, wallet server, and 9-language SDK bindings, delegates to the same Rust execution and verification stack with zero Node.js runtime requirement.

## Choose your path

Pick the workflow that matches how your team builds on Midnight:

| If you are... | Start here | What you get |
| --- | --- | --- |
| **Writing Compact contracts** | [60-Second Quickstart](/getting-started/quickstart) | Scaffold a project, compile `contract.mpir`, run millisecond simulator tests, audit privacy (`MP001`–`MP005`), and profile Halo2 `k` budgets. |
| **Prototyping in the browser** | [Web Playground IDE](/guides/playground) | Zero-install in-browser Compact IDE with Ledger 9 simulation, LSP diagnostics, privacy auditing, 5D profiling, and multi-language codegen. |
| **Testing & fuzzing contract state** | [Circuit Simulator & Invariants](/guides/simulator) | In-process `SimWorld`, live ZKIR v3.2 constraint checking, cheatcodes, state diffs, snapshots, and stateful invariant fuzzing with delta shrinking. |
| **Building a web or React dApp** | [Web & React Wallet Stack](/wallet/web-and-react) & [Wallets & Networks](/guides/wallets-and-networks) | Universal CAIP-372 wallet discovery (`@moonproof/wallet`), Shadow DOM connect modal (`@moonproof/wallet-ui`), and React hooks (`@moonproof/react`). |
| **Running wallet backends or mobile apps** | [Wallet Server](/wallet/wallet-server) & [Desktop, Mobile & Extension](/wallet/desktop-mobile-and-extension) | Headless HTTP wallet daemon (`moonproof wallet serve`, 14 routes), Flutter desktop/mobile wallets, `moonproof-dapp-bridge`, and zero-key Chrome MV3 extension. |
| **Building a backend or app SDK** | [Multi-Language SDKs](/sdks/overview) | Typed contract bindings and shared simulator/client engines for Rust, TypeScript, Python, Go, Kotlin, Swift, C#, Ruby, and [Dart/Flutter](/sdks/dart-flutter). |
| **Running CI security & cost gates** | [Privacy Auditing](/guides/privacy-auditing) & [Profiling](/guides/profiling) | Static + dynamic privacy leak checks (`MP001`–`MP005`, SARIF 2.1.0), 85% `k`-cliff warnings, 5D block-budget checks, and `.moonproof-profile` regression gates. |
| **Working with AI coding agents** | [AI Agents & MCP](/reference/ai-agents) | Native stdio JSON-RPC 2.0 MCP server (`moonproof mcp`), Compact Agent Skills (`moonproof agent init`), deterministic `--json` output, and `/llms.txt`. |

## What ships in Moonproof

| Component | Crate / package / command | Purpose |
| --- | --- | --- |
| **Native CLI (32 commands)** | `moonproof` (`crates/cli`) | Single binary covering `init`, `pkg`, `build`, `codegen`, `watch`, `test`, `check`, `audit`, `profile`, `fmt`, `fixup`, `lsp`, `mcp`, `agent`, `deploy`, `verify`, `contract`, `wallet`, `faucet`, `network`, `dev`, `console`, `run`, `tx`, `inspect`, `prove`, `toolchain`, `config`, `doctor`, `status`, `completions`, and `version`. Includes the interactive `console` REPL, 9-language `run` script runner, `moonproof wallet serve` (14 HTTP routes), and dual Ledger 8 & Ledger 9 support (`moonproof dev start --ledger 8\|9`). |
| **Universal Wallet & React UI Stack** | `@moonproof/{wallet,wallet-ui,react,extension}`, `moonproof-dapp-bridge`, `moonproof wallet serve` | Headless CAIP-372 discovery, Shadow DOM modal UI, React hooks, 14-route HTTP wallet daemon, local `moonproof-dapp-bridge` relay, Flutter desktop/mobile wallets, and zero-key Chrome MV3 companion extension. See [Web & React](/wallet/web-and-react), [Wallet Server](/wallet/wallet-server), and [Desktop, Mobile & Extension](/wallet/desktop-mobile-and-extension). |
| **Browser Web Playground IDE** | `playground-wasm` | Zero-install browser IDE combining Ledger 9 MoonVM simulation, LSP diagnostics, privacy auditing, 5D profiling, and multi-language codegen. See [Web Playground IDE](/guides/playground). |
| **MoonVM Bytecode Executor** | `moonproof-runtime` (`crates/runtime`) | Lazy flat register-slot bytecode compiler (`bytecode.rs`) over `MoonIr` delivering **19x faster reads** and **7.6x faster constructors** with automatic AST fallback and bit-identical Ledger 9 equivalence. |
| **Direct ZKIR v3.2 Compiler** | `moonproof-zkir-compiler` (`crates/zkir-compiler`) | Compiles `MoonIr` directly to Midnight ZKIR v3.2 with **16/16 Compact fixture parity**, static `Fold`/`Map` unrolling, SSA constant folding/CSE, Rayon parallel compilation, and Halo2 `k`-reducing optimizations. |
| **High-Throughput Native Prover** | `moonproof-prover`, `moonproof-server`, `moonproof prove` | Local Halo2/ZKIR proving engine and drop-in Midnight HTTP proof server (11 protocol routes) with a 32-circuit LRU `ParsedCircuitCache`, 4-slot single-flight ZSwap/DUST cache, and on-demand Halo2 SRS caching. |
| **Circuit Simulator & Invariants** | `moonproof-simulator`, `moonproof-testkit` | In-process `SimWorld` with live ZKIR v3.2 constraint verification, cheatcodes (`prank`, `warp`, `deal`, snapshots), ledger state diffs, 5D `SimProfiler`, and stateful invariant fuzzing with automatic counterexample shrinking. |
| **Privacy Auditor (`MP001`–`MP005`)** | `moonproof-privacy-audit` (`crates/privacy-audit`) | Zero-ledger inter-procedural static taint analyzer (human, JSON, SARIF 2.1.0) plus dynamic runtime transcript leak checking across CLI, LSP, browser playground, and all 9 SDK languages. |
| **5D Circuit & DUST Profiler** | `moonproof profile` + `SimProfiler` | Exact Halo2 `k`/row analysis, 85% `k`-cliff headroom alerts, per-opcode ZKIR histograms, 5D per-transaction block budget checks, DUST fee estimates, `.moonproof-profile` CI diffs, and live simulator profiling. |
| **Compact Package Manager** | `moonproof pkg` | Node-free dependency manager (`path`, `git`, HTTPS `npm` tarballs with custom `--registry`) with canonical SHA-256 `moonproof.lock`, offline cache, pragma checks, and automatic `COMPACT_PATH` wiring. |
| **Sans-I/O Deployer & Session Engine** | `moonproof deploy` (`crates/contracts`, `crates/session`) | Sans-I/O `DeployMachine` and `@`-sentinel engine (`@wallet`, `@contract:<name>`, `@domain:<label>`, `@hex32:<value>`, `@now`, `@nonce`) with crash-safe atomic `.moonproof/deployments/<network>.toml` journals, `--resume`, and incremental verifier-key maintenance passes. |
| **Indexer v4 Client** | `moonproof-indexer` (`crates/indexer`) | Typed GraphQL HTTP and WebSocket client covering all 9 Midnight Indexer v4 subscriptions (blocks, contract actions, shielded/unshielded/DUST sync, and transaction status). |
| **Zero-Compose Ephemeral Sandboxes** | `moonproof-harness` (`crates/harness`) | Direct Bollard Docker orchestration for `moonproof dev` and `moonproof test --integration` with dual Ledger 8/9 stacks, no `docker-compose.yml` required, and `docker commit` warm-cache snapshots. |
| **9-Language SDKs** | `moonproof` (Rust), `@moonproof/*` (TS/Node/WASM), UniFFI, FRB | Typed contract codegen and shared simulator/client APIs for Rust, TypeScript/JS, Python, Go, Kotlin, Swift, C#, Ruby, and [Dart/Flutter](/sdks/dart-flutter). |
| **Native MCP Server & Agent Skills** | `moonproof mcp`, `moonproof agent init` | Zero-Node stdio JSON-RPC 2.0 MCP server with 6 atomic tools, 4 MCP resources, and 3 progressive-disclosure Compact Agent Skill bundles. |

## Core design principles

- **One declarative manifest (`moonproof.toml`):** Networks, named accounts, contract dependency graphs, constructor sentinels, codegen targets, Compact dependencies, test defaults, toolchain pins, and privacy audit allowlists live in one schema-validated file.
- **Fast local iteration:** Execute `contract.mpir` (or lifted stock `contract/index.js`) in-process in milliseconds without Docker or full proof generation, then opt into live ZKIR verification when validating constraints.
- **Strict verification boundaries:** Automated CI checks enforce ledger isolation (`crates/ledger`), runtime/WASM dependency hygiene, secret redaction, and 3-way differential conformance across 16 real Compact contract fixtures.
- **Structured automation by default:** Global `--json` works on every subcommand with valid JSON on `stdout` and logs on `stderr`, paired with `AGENTS.md` playbooks in every scaffolded project.

## Where to go next

- [Install Moonproof & pin `compactc`](/getting-started/installation) — install the CLI, proof server, wallet server, and pinned Compact toolchains.
- [60-Second Quickstart](/getting-started/quickstart) — scaffold, build, test, audit, profile, and deploy a contract end to end.
- [Configuration (`moonproof.toml`)](/guides/configuration) — review every manifest section and validation rule.
- [Architecture & Conformance](/reference/architecture) — inspect the MoonVM pipeline, ZKIR v3.2 compiler, FFI bridges, and conformance suite.
