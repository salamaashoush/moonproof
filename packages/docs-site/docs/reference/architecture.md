---
title: Architecture & Conformance
description: End-to-end architecture of Moonproof — MoonIr schema v3, MoonVM register bytecode executor, direct ZKIR v3.2 compiler, Foundry simulation FFI bridges, ledger isolation, and 16-fixture 3-way conformance.
---

# Architecture & Conformance

Moonproof is a modular Rust workspace anchored around a single portable intermediate representation (`MoonIr`, serialized as `contract.mpir`) and strict crate-level dependency boundaries enforced automatically in CI by `cargo xtask`. Every runtime feature, from millisecond contract execution and direct ZKIR v3.2 compilation to privacy auditing and 9-language FFI bindings, operates over the same `MoonIr` model.

## Compilation & execution pipeline

Contracts enter Moonproof either from a `MoonIr`-emitting `compactc` toolchain (`contract.mpir`, schema v3) or by lifting stock `compactc` output (`contract/index.js`) in memory via `moonproof-compact-lift`. From `MoonIr`, execution, verification, auditing, and code generation fan out cleanly:

```text
  .compact source
        │
        ├──► compactc (MoonIr fork) ──────► contract.mpir (MoonIr schema v3)
        └──► stock compactc ──► index.js ──► moonproof-compact-lift ──► MoonIr
                                                                          │
        ┌──────────────────────────┬──────────────────────┬───────────────┴──────────────┐
        ▼                          ▼                      ▼                              ▼
  MoonVM Executor          Direct ZKIR v3.2        Privacy Auditor               9-Language Codegen
  (crates/runtime)         (crates/zkir-compiler)  (crates/privacy-audit)        (crates/codegen)
  • VmSession              • 16/16 fixture parity  • Zero-ledger crate           • Rust, TS, Python, Go,
  • bytecode.rs (register) • Static Fold/Map unroll• MP001–MP005 fixed-point       Kotlin, Swift, C#,
  • Inline VmVal           • SSA folding & CSE     • CLI, LSP, WASM & Sim          Ruby, Dart/Flutter
  • Direct FabPlan         • Rayon parallel build
  • Auto AST fallback      • Halo2 k-reducing opt
```

### MoonVM register bytecode executor

`moonproof-runtime` executes `MoonIr` contracts through `VmSession` and a lazy flat register-slot bytecode compiler (`crates/runtime/src/ir/bytecode.rs`):

- **Lazy register compilation:** On first invocation, each circuit and constructor body compiles into a dense slice of fixed-size register instructions executing over a thread-local pooled `Vec<VmVal>` stack, removing AST recursion and per-variable hash map lookups on hot paths.
- **Compact inline `VmVal`:** Common Compact scalar shapes (`Null`, `Bool`, `Int`, and 32-byte `Field` / `Bytes<32>` values) stay inline with zero heap allocation, while vectors and structs use `Arc<[T]>` slices for `O(1)` cloning and indexed field access.
- **Direct `FabPlan` encoding:** Precompiled `FabPlan` descriptors encode and decode Midnight `AlignedValue` atoms directly without repeatedly traversing type metadata.
- **Performance with automatic fallback:** Benchmarks against the AST walker show **19x faster reads** and **7.6x faster constructors**. Any unsupported or experimental IR construct returns `None` during bytecode compilation and falls back transparently to `interp.rs` with bit-identical Ledger 9 state and transcript equivalence.

### Direct `MoonIr` to ZKIR v3.2 compiler

`crates/zkir-compiler` lowers `MoonIr` directly into Midnight **ZKIR v3.2** (`moonproof_ledger::zkir_v3::IrSource`), in-process Halo2 proving/verifying keys, and `compiler/contract-manifest.json` artifacts:

- **16/16 Compact fixture parity:** Verified across all 16 reference Compact fixtures, matching Ledger 9 proof constraints and public input layouts.
- **Static `Fold` and `Map` unrolling:** Unrolls statically bounded higher-order loops into guarded straight-line SSA before constraint emission.
- **SSA constant folding and CSE:** Eliminates redundant arithmetic, folds constant expressions, and deduplicates common subexpressions across lowered circuits.
- **Parallel multi-circuit compilation:** Uses Rayon to lower and optimize independent contract circuits concurrently across available CPU cores.
- **Halo2 `k`-reducing optimizations:** Constant-folding ECDSA scalar/generator terms into `load_constant` instructions reduces constraint rows enough to cut **1 full bit of Halo2 `k`** (halving proving key size and proving time on cliff-adjacent circuits).

## Foundry simulation & polyglot FFI architecture

Moonproof's simulator and stateful invariant fuzzer run inside Rust once and project uniformly into every supported host language with zero foreign-callback FFI overhead:

```text
  moonproof-simulator (SimWorld, SimProfiler, StateDiff, InvariantDriver pull-stepper)
          │
          ▼
  moonproof-testkit (Chain, ContractChain, ChainInvariantSession)
          │
          ├──► Native Rust tests (direct async Rust API, zero FFI)
          ├──► NAPI-RS bridge (packages/node)        ──► TypeScript / JavaScript (Node & Bun)
          ├──► UniFFI bridge (crates/ffi)            ──► Python, Go, Kotlin, Swift, C#, Ruby
          └──► Flutter Rust Bridge (crates/flutter-sdk) ──► Dart / Flutter
```

### Pull-stepper invariant fuzzing (`InvariantDriver`)

Traditional cross-language invariant fuzzers pass host-language closures across FFI boundaries, paying per-step marshaling costs and risking thread-affinity deadlocks. Instead, `moonproof-simulator` exposes `InvariantDriver` (wrapped by `ChainInvariantSession` in `moonproof-testkit`) as a **pull-stepper state machine**:

1. The host language asks the Rust driver for the next deterministic action choice, seed, or shrink replay step.
2. The host executes its typed contract handler against `Chain` and reports success, expected revert, or invariant failure back into Rust.
3. Rust drives PRNG scheduling, snapshot/rollback, and delta-debugging counterexample shrinking entirely in native code across all 9 languages.

See the [Foundry-Grade Simulator guide](/guides/foundry-simulator) for usage examples.

## Workspace layer map

| Layer | Crates & packages | Responsibility |
| --- | --- | --- |
| **Ledger Isolation** | `crates/ledger` | Sole workspace crate allowed to depend on upstream `midnight-*` crates. Exposes stable internal types and switches ledger generations (Ledger 9 default, optional `ledger8` feature). |
| **Runtime & MoonVM** | `crates/runtime-ir`, `crates/runtime` | `MoonIr` schema v3 CBOR model, MoonVM register bytecode executor, zero-cost-when-off `ExecutionTrace` and `IrCoverageCollector`, ADT ledger ops, and WASM-safe execution. |
| **Direct ZKIR Compiler & Lifter** | `crates/zkir-compiler`, `crates/compact-lift`, `crates/compactc-runner` | Direct `MoonIr` to ZKIR v3.2 lowering, OXC-backed lifter from stock `contract/index.js` to `MoonIr`, and pinned `compactc` runner with `COMPACT_PATH` wiring. |
| **Zero-Ledger Privacy & Playground** | `crates/privacy-audit`, `crates/playground-wasm` | Standalone zero-ledger `MP001`–`MP005` static taint analyzer and browser WASM bundle powering the in-browser Midnight Playground (simulation, LSP, audit, profiling, codegen). |
| **Prover & Proof Server** | `crates/prover`, `crates/proof-backend`, `crates/proof-server` | Native Halo2/ZKIR proving engine, SRS and ZSwap/DUST key resolution, local/remote backend trait, and Axum HTTP proof server (11 routes). |
| **Simulator, Contracts & Profiler** | `crates/simulator`, `crates/contracts`, `crates/session` | `SimWorld`, live ZKIR checks, cheatcodes, `SimProfiler`, `InvariantDriver`, CLI 5D profiler, atomic deployment journal, and sans-I/O `DeployMachine`. |
| **Wallet, Keystore & Network Clients** | `crates/keystore`, `crates/wallet`, `crates/indexer-client`, `crates/node-client` | Argon2id + AES-256-GCM keystores, OS keychain bridges, HD derivation, unshielded/shielded/DUST sub-wallets, GraphQL v4 + WebSocket indexer client, and Substrate RPC client. |
| **Config & Testkit** | `crates/config`, `crates/testkit`, `crates/test`, `crates/dapp`, `crates/moonproof` | Layered `moonproof.toml` schema + `Config::validate()`, `Chain` / `ContractChain` / `ChainInvariantSession`, multi-process coverage & audit aggregation, and the `moonproof` Rust SDK facade. |
| **Codegen & Polyglot Bindings** | `crates/codegen-core`, `crates/codegen`, `crates/ffi`, `crates/flutter-sdk`, `packages/{runtime,node,sdk,wallet,wallet-ui,react,extension}` | 9-language deduplicated codegen, UniFFI/NAPI-RS/FRB bridges, browser WASM runtime, and universal web/mobile wallet stack. |
| **Editor, LSP & Agentic Stack** | `crates/lsp`, `crates/mcp`, `editors/{vscode,zed}`, `evals/` | Compiler-backed Compact LSP (`tower-lsp-server` + `tree-sitter-compact`), VS Code & Zed extensions, native stdio MCP server (`moonproof mcp`), and 4-arm LLM eval suite. |
| **CLI, Harness & Wallet App** | `crates/cli`, `crates/harness`, `crates/console`, `crates/wallet-server`, `crates/dapp-bridge`, `apps/moonproof_wallet` | Single-binary `moonproof` CLI (32 commands), Bollard local devnet harness, interactive console, wallet RPC bridge, and Flutter wallet app. |

## Enforced CI invariants (`cargo xtask`)

Every pull request and pre-merge gate (`just ready`) enforces three automated structural boundaries:

1. **Zero-Ledger Isolation Boundary (`cargo xtask check-ledger-boundary`):** No crate outside `crates/ledger` may import any upstream `midnight-*` crate directly. Pure-analysis crates such as `crates/privacy-audit` stay completely free of ledger dependencies so they compile rapidly in CLI, LSP, and `crates/playground-wasm` browser targets.
2. **Runtime & WASM Budget Boundary (`cargo xtask check-runtime-boundary`):** Runtime crates (`moonproof-runtime`, `moonproof-runtime-ir`, `moonproof-privacy-audit`) may never pull in toolchain or host-only crates (`compactc-runner`, `bollard`, `reqwest`, `oxc`), and the gzipped `@moonproof/runtime` WASM bundle must stay under **800 KB**.
3. **Secret Redaction Gate (`cargo xtask check-debug-secrets`):** No type holding `Secret<T>` may derive `Debug`, preventing accidental mnemonic, seed, or private-key leakage into logs or panics.

## 16-fixture 3-way differential conformance

Moonproof verifies semantic fidelity continuously through a 3-way differential conformance suite (`just conformance`, `crates/compact-lift/tests/upstream_conformance.rs`):

```text
Upstream @midnight-ntwrk/compact-runtime (JS)
        ===  MoonIr from contract.mpir (Rust MoonVM / IrExecutable)
        ===  Lifted contract/index.js (Rust via moonproof-compact-lift)
```

Across **16 compiled Compact contract fixtures** (`adder`, `adder_caller`, `caller_probe`, `caller_proxy`, `counter`, `curve_points`, `members`, `mint`, `predicate_registry`, `registry`, `schnorr`, `schnorr_gate`, `timelock`, `token_deposit`, `unshielded_payout`, `vault`), Moonproof asserts byte-for-byte equivalence across constructors, stateful calls, cross-contract invocations, and revert boundaries for:

- **On-chain state:** Serialized `ContractState` / `ChargedState` bytes.
- **Typed I/O:** Circuit `input` and `output` `AlignedValue` atoms and alignment segments.
- **Transcripts:** `privateTranscriptOutputs` and `publicTranscript` op sequences (including `popeq` read results).
- **Shielded accounting:** `ZswapLocalState` (`currentIndex`, `inputs`, `outputs`).
- **Execution semantics:** Witness invocation ordering and exact revert parity.
