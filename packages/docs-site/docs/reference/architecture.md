# Architecture & Conformance

Moonproof is structured as a modular Rust workspace with strict dependency boundaries enforced automatically in CI via `cargo xtask`.

## Workspace layer map

| Layer | Crates | Responsibility |
| --- | --- | --- |
| **Ledger Isolation** | `crates/ledger` | **Sole crate** permitted to depend on `midnight-*` upstream packages. Exposes stable internal types and switches cleanly between ledger generations (Ledger 9 default, optional `ledger8` feature). |
| **Runtime & IR** | `crates/runtime-ir`, `crates/runtime` | Portable Compact IR model, zero-cost-when-off `ExecutionTrace` and `IrCoverageCollector`, ADT ledger ops, and WASM-safe contract execution (zero toolchain dependencies). |
| **Lifter & Compiler Runner** | `crates/compact-lift`, `crates/compactc-runner` | High-performance OXC-backed lifter turning stock `compactc` `contract/index.js` into `RuntimeIr` in memory, plus pinned `compactc` orchestration with `COMPACT_PATH` injection. |
| **Prover & Proof Server** | `crates/prover`, `crates/proof-backend`, `crates/proof-server` | Native Halo2/ZKIR proving engine, SRS/ZSwap key resolution, local/remote backend trait, and Axum HTTP proof server. |
| **Wallet, Keystore & Clients** | `crates/keystore`, `crates/wallet`, `crates/indexer-client`, `crates/node-client` | Argon2id + AES-256-GCM keystores, OS keychain bridges, HD derivation, unshielded/shielded/DUST sub-wallets, GraphQL v4 + WebSocket indexer client, and Substrate RPC node client. |
| **Contracts, Audit & Profile** | `crates/contracts`, `crates/simulator`, `crates/session` | Static IR taint analyzer (`MP001`–`MP005`), ZKIR 5D block-budget & DUST profiler, in-process simulator, atomic deployment journal, and sans-I/O `DeployMachine`. |
| **Config & Testkit** | `crates/config`, `crates/testkit`, `crates/test`, `crates/dapp`, `crates/moonproof` | Layered `moonproof.toml` schema + `Config::validate()`, multi-process coverage & privacy audit aggregation, typed Rust test macros, and single-crate `moonproof` facade. |
| **Codegen & Bindings** | `crates/codegen-core`, `crates/codegen`, `crates/ffi`, `packages/{runtime,node,sdk}` | 9-language deduplicated codegen with cross-language identifier clash detection, UniFFI bindings, NAPI addon, and browser WASM packages. |
| **Editor, LSP & Agentic Platform** | `crates/lsp`, `crates/mcp`, `editors/{vscode,zed}`, `evals/` | Compiler-backed Compact Language Server (`tower-lsp-server` + `tree-sitter-compact`), VS Code & Zed extensions, native JSON-RPC 2.0 MCP server (`moonproof mcp`), Agent Skills scaffolding (`moonproof agent init`), and deterministic 4-arm LLM eval suite. |
| **CLI, Harness & Wallet App** | `crates/cli`, `crates/harness`, `crates/console`, `crates/wallet-server`, `crates/dapp-bridge`, `crates/flutter-sdk`, `apps/moonproof_wallet` | Single-binary `moonproof` CLI (32 commands), Bollard local devnet harness, interactive console, wallet RPC bridge, and Flutter/Dart wallet app. |

## Enforced CI invariants (`xtask`)

Every PR and pre-merge gate (`just ready`) enforces three automated structural checks:

1. **Ledger Boundary (`cargo xtask check-ledger-boundary`):** No crate outside `crates/ledger` may import any `midnight-*` crate directly.
2. **Runtime & WASM Budget Boundary (`cargo xtask check-runtime-boundary`):** Runtime crates (`moonproof-runtime`, `moonproof-runtime-ir`, etc.) may never pull in toolchain crates (`compactc-runner`, `bollard`, `reqwest`, `oxc`, etc.), and the `@moonproof/runtime` gzipped WASM bundle must stay under **800 KB**.
3. **Secret Redaction Gate (`cargo xtask check-debug-secrets`):** No type holding `Secret<T>` may derive `Debug` (preventing accidental mnemonic or key leakage in logs).

## 3-Way Differential Conformance

Moonproof validates semantic fidelity with a real 3-way differential conformance suite (`just conformance`, `crates/compact-lift/tests/upstream_conformance.rs`):

```text
Upstream @midnight-ntwrk/compact-runtime (JS)
        ===  Fork runtime-ir.cbor (Rust)
        ===  Lifted contract/index.js (Rust via moonproof-compact-lift)
```

Across 14 real compiled contract fixtures (`counter`, `adder`, `caller_probe`, `registry`, `members`, `curve_points`, `schnorr`, `schnorr_gate`, `timelock`, `mint`, `token_deposit`, `vault`, `unshielded_payout`, `predicate_registry`), Moonproof asserts byte-for-byte equivalence of:
- `ChargedState`
- Input and output `AlignedValue`
- `privateTranscriptOutputs` and `publicTranscript` (including `popeq` results)
- `ZswapLocalState`
- Witness invocation logs and revert parity
