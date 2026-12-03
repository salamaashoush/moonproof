---
title: Architecture & Conformance
description: End-to-end architecture of Moonproof — MoonIr schema v1-v3, MoonVM register bytecode executor, direct ZKIR v3.2 compiler, circuit simulator FFI bridges, ledger isolation, and differential conformance.
---

# Architecture & Conformance

Moonproof is a modular Rust workspace anchored around a single portable intermediate representation (`MoonIr`, serialized as `contract.mpir`) and strict crate-level dependency boundaries enforced automatically in CI by `cargo xtask`. Every runtime feature, from millisecond contract execution and direct ZKIR v3.2 compilation to privacy auditing and 9-language FFI bindings, operates over the same `MoonIr` model.

## Compilation & execution pipeline

Contracts enter Moonproof either from a `MoonIr`-emitting `compactc` toolchain (`contract.mpir`, up to schema v3) or by lifting stock `compactc` output (`contract/index.js`) in memory via `moonproof-compact-lift` (which emits schema v2). `moonproof-runtime-ir` supports schema versions **`1..=3`**: schema v3 adds optional language-agnostic metadata, debug spans, capability, workflow, and privacy sections that are omitted on the wire when absent, preserving byte-for-byte compatibility with schema v1 and v2 artifacts.

`moonproof-runtime-ir` also provides a dependency-free `FieldLayout` engine implementing Midnight's **`31`-byte field-element chunking** and foreign-field limb splits (`SPLIT_192` / `SPLIT_204`), shared identically across MoonVM, the ZKIR compiler, and browser WASM runtimes without pulling in ledger crates.

```mermaid
flowchart TB
  SRC[".compact Source"]

  subgraph Ingest ["Frontend & IR Ingestion"]
    direction LR
    FORK["compactc fork\ncontract.mpir (v1–v3)"]
    STOCK["stock compactc → index.js\ncompact-lift (v2)"]
  end

  IR["MoonIr (contract.mpir)\nSchema v1–v3 · FieldLayout"]

  subgraph Engines ["Core Moonproof Engines"]
    direction LR
    VM["MoonVM Executor\ncrates/runtime"]
    ZKIR["Direct ZKIR v3.2\ncrates/zkir-compiler"]
    AUD["Privacy Auditor\ncrates/privacy-audit"]
    CG["9-Language Codegen\ncrates/codegen"]
  end

  SRC --> FORK --> IR
  SRC --> STOCK --> IR
  IR --> VM
  IR --> ZKIR
  IR --> AUD
  IR --> CG

  classDef src fill:#e0e7ff,stroke:#4338ca,color:#1e1b4b
  classDef ingest fill:#ede9fe,stroke:#6d28d9,color:#2e1065
  classDef core fill:#ccfbf1,stroke:#0f766e,color:#042f2e
  classDef engine fill:#dbeafe,stroke:#1d4ed8,color:#172554
  class SRC src
  class FORK,STOCK ingest
  class IR core
  class VM,ZKIR,AUD,CG engine
```

### MoonVM register bytecode executor

`moonproof-runtime` executes `MoonIr` contracts through `VmSession` and a lazy flat register-slot bytecode compiler (`crates/runtime/src/ir/bytecode.rs`):

- **Lazy register compilation:** On first invocation, each circuit and constructor body compiles into a dense slice of fixed-size register instructions executing over a thread-local pooled `Vec<VmVal>` stack, removing AST recursion and per-variable hash map lookups on hot paths.
- **Compact inline `VmVal`:** Common Compact scalar shapes (`Null`, `Bool`, `Int`, and 32-byte `Field` / `Bytes<32>` values) stay inline with zero heap allocation, while vectors and structs use `Arc<[T]>` slices for `O(1)` cloning and indexed field access.
- **Direct `FabPlan` encoding:** Precompiled `FabPlan` descriptors encode and decode Midnight `AlignedValue` atoms directly without repeatedly traversing type metadata.
- **Performance with deterministic AST fallback:** Benchmarks against the AST walker show **19x faster reads** and **7.6x faster constructors**. MoonVM executes the register bytecode path whenever `trace_level == TraceLevel::Off && coverage.is_none()`. When a circuit contains an unsupported or experimental IR construct, or whenever execution tracing (`TraceLevel != Off`) or `IrCoverageCollector` is active, MoonVM routes transparently through the instrumented AST walker (`interp.rs`) with bit-identical Ledger 9 state and transcript equivalence.

### Direct `MoonIr` to ZKIR v3.2 compiler

`crates/zkir-compiler` lowers `MoonIr` directly into Midnight **ZKIR v3.2** (`moonproof_ledger::zkir_v3::IrSource`), in-process Halo2 proving/verifying keys, and `compiler/contract-manifest.json` artifacts:

- **16/16 Compact fixture parity:** `crates/zkir-compiler/tests/fixtures_parity.rs` verifies all **16** reference Compact fixtures compile to ZKIR v3.2, matching Ledger 9 proof constraints and public input layouts.
- **Static `Fold` and `Map` unrolling:** Unrolls statically bounded higher-order loops into guarded straight-line SSA before constraint emission.
- **SSA wire-bound & boolean tracking:** Tracks static upper bounds (`known_max`) and boolean invariants (`known_bool`) across SSA wires to avoid redundant range checks, emit zero-row Halo2 `constrain_eq` assertions, lower conditional selects through `cond_select` `Or`, and accelerate `CastFromBytes` / `FieldToBytes` via `div_mod_power_of_two`.
- **Constant folding & CSE:** Eliminates redundant arithmetic and deduplicates pure `into_coordinates` and `load_constant` operations across lowered circuits.
- **Native Ed25519 + ECDSA lowering & `k`-reduction:** Lowers native **Ed25519** and **secp256r1 / secp256k1 ECDSA** operations directly, folding constant generator and scalar terms into `load_constant` instructions to cut constraint rows from **`k=17` down to `k<=16`** (halving proving key size and proving time on cliff-adjacent circuits).
- **Parallel multi-circuit compilation:** Uses Rayon to lower and optimize independent contract circuits concurrently across available CPU cores.

## Circuit simulator & polyglot FFI architecture

Moonproof's simulator and stateful invariant fuzzer run inside Rust once and project uniformly into every supported host language with zero foreign-callback FFI overhead:

```mermaid
flowchart LR
  SIM["moonproof-simulator\nSimWorld · SimProfiler · StateDiff\nInvariantDriver (Pull-Stepper)"]
  TK["moonproof-testkit\nChain · ContractChain\nChainInvariantSession"]

  subgraph Bridges ["Zero-Callback Host Bridges"]
    direction TB
    RS["Native Rust\nDirect async API (zero FFI)"]
    NAPI["NAPI-RS · packages/node\nTypeScript & JavaScript (Node / Bun)"]
    UNI["UniFFI · crates/ffi\nPython · Go · Kotlin · Swift · C# · Ruby"]
    FRB["Flutter Rust Bridge · crates/flutter-sdk\nDart & Flutter (5 Platforms)"]
  end

  SIM --> TK
  TK --> RS
  TK --> NAPI
  TK --> UNI
  TK --> FRB

  classDef sim fill:#e0e7ff,stroke:#4338ca,color:#1e1b4b
  classDef tk fill:#ccfbf1,stroke:#0f766e,color:#042f2e
  classDef bridge fill:#f1f5f9,stroke:#475569,color:#0f172a
  class SIM sim
  class TK tk
  class RS,NAPI,UNI,FRB bridge
```

### Pull-stepper invariant fuzzing (`InvariantDriver`)

Traditional cross-language invariant fuzzers pass host-language closures across FFI boundaries, paying per-step marshaling costs and risking thread-affinity deadlocks. Instead, `moonproof-simulator` exposes `InvariantDriver` (wrapped by `ChainInvariantSession` in `moonproof-testkit`) as a **pull-stepper state machine**:

1. The host language asks the Rust driver for the next deterministic action choice, seed, or shrink replay step.
2. The host executes its typed contract handler against `Chain` and reports success, expected revert, or invariant failure back into Rust.
3. Rust drives PRNG scheduling, snapshot/rollback, and delta-debugging counterexample shrinking entirely in native code across all 9 languages.

See the [Circuit Simulator & Invariants guide](/guides/simulator) for usage examples.

## Workspace layer map

| Layer | Crates & packages | Responsibility |
| --- | --- | --- |
| **Ledger Isolation** | `crates/ledger` | Sole workspace crate allowed to depend on upstream `midnight-*` crates. Exposes stable internal types and switches ledger generations (Ledger 9 default, optional `ledger8` feature). |
| **Runtime & MoonVM** | `crates/runtime-ir`, `crates/runtime`, `crates/witness-adapters` | `MoonIr` schema v1–v3 CBOR model and `FieldLayout`, MoonVM register bytecode executor, zero-cost-when-off `ExecutionTrace` and `IrCoverageCollector`, ADT ledger ops, reusable witness adapters, and WASM-safe execution. |
| **Direct ZKIR Compiler & Lifter** | `crates/zkir-compiler`, `crates/compact-lift`, `crates/compactc-runner` | Direct `MoonIr` to ZKIR v3.2 lowering, OXC-backed lifter from stock `contract/index.js` to `MoonIr` v2, and pinned `compactc` runner with `COMPACT_PATH` wiring. |
| **Zero-Ledger Privacy & Playground** | `crates/privacy-audit`, `crates/playground-wasm` | Standalone zero-ledger `MP001`–`MP005` static taint analyzer and browser WASM bundle powering the in-browser Midnight Playground (simulation, LSP, audit, profiling, codegen). |
| **Prover & Proof Server** | `crates/prover`, `crates/proof-backend`, `crates/proof-server` | Native Halo2/ZKIR proving engine, SRS and ZSwap/DUST key resolution, local/remote backend trait, and Axum HTTP proof server (11 routes). |
| **Simulator, Contracts & Session** | `crates/simulator`, `crates/contracts`, `crates/session` | Layer 1 `Simulator` & Layer 2 `SimWorld`/`CircuitSimulator`, live ZKIR checks, cheatcodes, `SimProfiler`, `InvariantDriver`, atomic deployment journal, and sans-I/O `DeployMachine`. |
| **Wallet, Keystore & Network Clients** | `crates/keystore`, `crates/wallet`, `crates/indexer-client`, `crates/node-client` | Argon2id + AES-256-GCM keystores, OS keychain bridges, HD derivation, unshielded/shielded/DUST sub-wallets, GraphQL v4 + WebSocket indexer client, and Substrate RPC client. |
| **Config, Testkit & Rust Facades** | `crates/config`, `crates/testkit`, `crates/test`, `crates/dapp` (`moonproof-dapp`), `crates/moonproof` | Layered `moonproof.toml` schema + `Config::validate()`, `Chain` / `ContractChain` / `ProviderChain` / `NetworkChain` / `ChainInvariantSession`, multi-process coverage & audit aggregation, the `moonproof-dapp` single-import Rust dApp facade, and the `moonproof` Rust SDK crate. |
| **Codegen & Polyglot Bindings** | `crates/codegen-core`, `crates/codegen`, `crates/codegen-build`, `crates/ffi`, `crates/flutter-sdk`, `packages/{runtime,node,test,wasm,sdk,midnight-js-provider,wallet,wallet-ui,react,extension}` | 9-language deduplicated codegen + Cargo `build.rs` integration, UniFFI/NAPI-RS/FRB bridges, browser WASM runtime & simulator, CAIP-372 `dapp-connector-api` v4.1.0 shim, and universal web/extension/React wallet stack. |
| **Editor, LSP & Agentic Stack** | `crates/lsp`, `crates/mcp`, `editors/{vscode,zed}`, `evals/` | Compiler-backed Compact LSP (`tower-lsp-server` + `tree-sitter-compact`), VS Code & Zed extensions, native stdio MCP server (`moonproof mcp`), and 4-arm LLM eval suite. |
| **CLI, Harness & Wallet App** | `crates/cli` (including `commands/console.rs`), `crates/harness`, `crates/wallet-server`, `crates/dapp-bridge`, `apps/moonproof_wallet` | Single-binary `moonproof` CLI (32 commands including the interactive `console` subcommand), Bollard zero-compose local devnet harness with warm-cache snapshots, local wallet JSON-RPC server, desktop/extension dApp bridge, and 5-platform Flutter wallet app. |

## Enforced CI invariants (`cargo xtask`)

Every pull request and pre-merge gate (`just ready`) enforces automated structural boundaries alongside workspace build orchestration via `cargo xtask`:

1. **Zero-Ledger Isolation Boundary (`cargo xtask check-ledger-boundary`):** No crate outside `crates/ledger` may import any upstream `midnight-*` crate directly. Pure-analysis crates such as `crates/privacy-audit` stay completely free of ledger dependencies so they compile rapidly in CLI, LSP, and `crates/playground-wasm` browser targets.
2. **Runtime & WASM Budget Boundary (`cargo xtask check-runtime-boundary`):** Runtime crates (`moonproof-runtime-ir`, `moonproof-runtime`, `moonproof-runtime-bindings`) may never pull in toolchain or host-only crates (`moonproof-compactc-runner`, `bollard`, `clap`, `axum`, `moonproof-codegen*`, etc.), and the gzipped `@moonproof/runtime` WASM bundle must stay under **`800 KiB`** (`819,200` bytes, overridable via `MOONPROOF_WASM_BUDGET_BYTES`).
3. **Secret Redaction Gate (`cargo xtask check-debug-secrets`):** No public type holding `Secret<T>` in binding-facing crates may derive `Debug`, preventing accidental mnemonic, seed, or private-key leakage into logs or panics.
4. **Additional `cargo xtask` automation:** `audit-surface` / `audit-surface-list` verify FFI export documentation parity, `gen-bindings` / `test-bindings` regenerate and exercise all UniFFI language packages, and `pgo` builds profile-guided optimized production binaries (`moonproof`, `moonproof-server`).

## Differential conformance & fixture parity

Moonproof verifies semantic fidelity across **16 compiled Compact contract fixtures** in `crates/test-fixtures/contracts/` (`adder`, `adder_caller`, `caller_probe`, `caller_proxy`, `counter`, `curve_points`, `members`, `mint`, `predicate_registry`, `registry`, `schnorr`, `schnorr_gate`, `timelock`, `token_deposit`, `unshielded_payout`, `vault`) through two complementary suites:

- **16/16 ZKIR v3.2 compilation parity (`crates/zkir-compiler/tests/fixtures_parity.rs`):** Compiles every exported provable circuit across all **16** fixtures to ZKIR v3.2 and verifies live execution transcripts against `IrSource::check`.
- **14-fixture 3-way differential conformance (`just conformance`, `crates/compact-lift/tests/upstream_conformance.rs`):** Runs byte-for-byte 3-way differential execution across all **14** standalone fixtures (while the 2 cross-contract fixtures, `adder_caller` and `caller_proxy`, are verified in `zkir-compiler` and the multi-contract simulator suites):

```mermaid
flowchart LR
  UP["Upstream\n@midnight-ntwrk/compact-runtime (JS)"]
  MP["MoonIr (contract.mpir)\nRust MoonVM / IrExecutable"]
  LF["Lifted contract/index.js\nRust moonproof-compact-lift"]
  EQ{"Byte-for-Byte Equivalence\nState · AlignedValue I/O · Transcripts · ZSwap · Reverts"}

  UP --> EQ
  MP --> EQ
  LF --> EQ

  classDef ref fill:#e0e7ff,stroke:#4338ca,color:#1e1b4b
  classDef eq fill:#ccfbf1,stroke:#0f766e,color:#042f2e
  class UP,MP,LF ref
  class EQ eq
```

Across constructors, stateful calls, and revert boundaries, Moonproof asserts byte-for-byte equivalence for:

- **On-chain state:** Serialized `ContractState` / `ChargedState` bytes.
- **Typed I/O:** Circuit `input` and `output` `AlignedValue` atoms and alignment segments.
- **Transcripts:** `privateTranscriptOutputs` and `publicTranscript` op sequences (including `popeq` read results).
- **Shielded accounting:** `ZswapLocalState` (`currentIndex`, `inputs`, `outputs`).
- **Execution semantics:** Witness invocation ordering and exact revert parity.
