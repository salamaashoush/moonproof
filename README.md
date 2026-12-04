# Moonproof

High-performance native Rust developer framework, simulator, static & dynamic privacy auditor, 5D circuit/DUST profiler, Compact package manager, compiler-backed LSP, native MCP server, local/HTTP prover, and 9-language SDK for the [Midnight](https://midnight.network) blockchain.

> **Note:** Moonproof is an independent, community-built project — not affiliated with or endorsed by Midnight Network.

## Highlights

- **Single-binary CLI (`moonproof`, 32 commands):** Project scaffolding (`init`), Node-free Compact package manager (`pkg`), build & multi-target codegen (`build`, `codegen`, `watch`), millisecond in-process simulation (`test`, `console`, `run`), offline CI gate (`check`), static & dynamic privacy auditing (`audit`), 5D circuit/DUST profiling (`profile`), formatting & migration (`fmt`, `fixup`), compiler-backed LSP (`lsp`), native MCP server & agent skills (`mcp`, `agent`), sans-I/O DAG & incremental deployment (`deploy`, `verify`, `contract`), wallets & faucet (`wallet`, `faucet`, `network`), local devnet (`dev`), low-level tx pipeline (`tx`, `inspect`), and local/HTTP proving (`prove`).
- **Zero-Docker In-Process Simulator & Deep IR Coverage:** Execute compiled Compact IR in milliseconds with `-vvv` execution traces, snapshots, per-branch/per-assert coverage (JSON + LCOV), and 3-way differential conformance against upstream `@midnight-ntwrk/compact-runtime`.
- **Static & Dynamic Privacy Auditing (`MP001`–`MP005`):** Catch raw/derived witness leaks, implicit control-flow leaks, constant commitment salts, and unconstrained witnesses via inter-procedural static IR taint analysis (human / JSON / SARIF 2.1.0) and dynamic runtime transcript auditing.
- **5D Circuit & Block-Budget Profiler:** Measure exact Halo2 `k`/rows, 85% `k`-cliff warnings, 5D block-budget bottlenecks, DUST deploy fees, and `.moonproof-profile` regression checks.
- **Universal Wallet & dApp Stack:** Headless `@moonproof/wallet` (zero `node:*`, CAIP-372 discovery, 9 built-in adapters), isolated Shadow DOM `@moonproof/wallet-ui` (5 themes), `@moonproof/react` hooks & `<ConnectButton />`, 14-route HTTP Wallet Server (`moonproof wallet serve`), 5-platform Flutter wallet app, and zero-key Chrome MV3 extension.
- **Browser Web Playground IDE:** Zero-install WebAssembly Compact IDE (`playground/`, `crates/playground-wasm`) running Ledger 9 simulation, 20-capability Compact LSP, privacy auditing, 5D ZKIR profiling, and live `esbuild-wasm` React dApp previews off the main thread.
- **IDE Extensions & Native AI Agent Stack:** Native [VS Code / Cursor](editors/vscode/README.md) and [Zed](editors/zed/README.md) Compact extensions powered by `moonproof lsp`, plus zero-Node `moonproof mcp` (6 atomic tools), `moonproof agent init` skills, and a deterministic 4-arm 9-task LLM eval suite ([`evals/`](evals/README.md) — **55.6% → 100.0% `secure_pass@1`**).
- **9-Language Typed Bindings & Drop-In Prover:** Rust (`crates/moonproof`), TypeScript/Node/Bun/Browser WASM (`packages/{node,runtime,wasm,wallet,wallet-ui,react,sdk,test,midnight-js-provider}`), UniFFI packages for Python, Go, Kotlin, Swift, C#, and Ruby (`bindings/ffi/`), plus Dart/Flutter (`crates/flutter-sdk`, `apps/moonproof_wallet`).

## 60-Second Quickstart

```bash
# 1. Install the release binary (macOS & Linux — verifies SHA-256 checksums)
curl -sSfL https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh | sh
# Windows (PowerShell):
# irm https://github.com/salamaashoush/moonproof/releases/latest/download/install.ps1 | iex

# 2. Scaffold a project (rust | typescript | python | go | kotlin | swift | csharp | ruby)
moonproof init my-counter --language typescript
cd my-counter

# 3. Build, test with coverage & privacy auditing, and profile circuits (zero Docker)
moonproof build
moonproof test --coverage --privacy-audit=fail
moonproof check --json
moonproof profile

# 4. Optional: bring up local Midnight devnet, fund a wallet, and deploy
moonproof dev start
moonproof wallet new dev
moonproof faucet --wallet dev
moonproof deploy --network localdev
moonproof doctor
moonproof dev stop
```

## Workspace Map

| Layer | Crates / Directories | Role |
|---|---|---|
| **CLI & Orchestration** | `crates/cli`, `crates/config`, `crates/session`, `crates/harness`, `crates/console` | Single-binary `moonproof` CLI (32 commands), layered `moonproof.toml`, sans-I/O `DeployMachine` + atomic journals, Bollard devnet harness, interactive console |
| **Ledger Isolation** | `crates/ledger` | **Sole crate** permitted to depend on `midnight-*` crates (ledger 9); enforced by `cargo xtask check-ledger-boundary` |
| **Contract pipeline** | `crates/compact-lift`, `crates/ir`, `crates/vm`, `crates/compactc-runner`, `crates/conformance` | Lifter (official compactc `contract/index.js` → MoonIr), MoonIr (`contract.mpir`), MoonVM executor with zero-cost-when-off tracer & coverage, `compactc`/`format-compact`/`fixup-compact` runner + error remediation, and the official-corpus conformance gate |
| **Audit, Profile & Sim** | `crates/contracts`, `crates/simulator`, `crates/testkit`, `crates/test`, `crates/test-macros` | `MP001`–`MP005` static privacy auditor, 5D ZKIR/DUST profiler, offline simulator, multi-process coverage & audit aggregation, Rust test macros |
| **Prover & Proof Server** | `crates/prover`, `crates/proof-backend`, `crates/proof-server` | Native Halo2/ZKIR prover with automatic ZSwap/DUST key & SRS resolution, local/remote backend, Midnight-compatible Axum HTTP server (`:6300`) |
| **Wallet & Clients** | `crates/keystore`, `crates/wallet`, `crates/indexer-client`, `crates/node-client`, `crates/wallet-server`, `crates/dapp-bridge`, `crates/dapp` | Argon2id + AES-256-GCM keystore + OS keychain, HD/balancer/unshielded/shielded/DUST wallet facade, GraphQL v4 + 9 WS subscriptions, Substrate RPC client, dApp bridge |
| **LSP, Editors & MCP** | `crates/lsp`, `crates/mcp`, `editors/{vscode,zed}`, `evals/` | Compiler-backed Compact LSP, VS Code & Zed extensions, native MCP stdio server (`moonproof mcp`), `moonproof agent init`, 9-task LLM eval harness |
| **Codegen & Polyglot SDKs** | `crates/codegen-core`, `crates/codegen`, `crates/codegen-build`, `crates/ffi`, `crates/flutter-sdk`, `crates/moonproof`, `packages/{node,runtime,sdk,midnight-js-provider}`, `bindings/ffi/*`, `apps/moonproof_wallet` | 9-language deduplicated codegen, NAPI-RS + browser WASM (<800 KB gzip), UniFFI host packages, `midnight-js` 5 drop-in proof provider, Flutter wallet app |
| **Documentation** | `packages/docs-site`, `docs/` | Rspress v2 developer documentation site (`llms.txt` / `llms-full.txt`), engineering rules, upstream pin map, and ADRs |

## TypeScript SDK (`@moonproof/sdk`)

Drop-in replacement for `@midnightntwrk/midnight-js-http-client-proof-provider` supporting remote HTTP, local native proving, and automatic fallback:

```typescript
import {
  httpClientProofProvider,
  localProofProvider,
  FallbackProofProvider,
  localProvingProvider,
  httpClientProvingProvider,
  createProofProvider,
} from "@moonproof/sdk";

// Remote HTTP proof provider
const remote = httpClientProofProvider("http://localhost:6300", zkConfigProvider);

// Local native Rust proving (no proof server process required)
const local = localProofProvider(zkConfigProvider);

// Try local first, fall back to remote on failure
const fallback = createProofProvider(
  new FallbackProofProvider(
    localProvingProvider(zkConfigProvider),
    httpClientProvingProvider("http://localhost:6300", zkConfigProvider),
  ),
);
```

## Proof Server API

`moonproof prove serve --bind 0.0.0.0:6300` (or `cargo run --release -p moonproof-server`) matches the official Midnight proof-server wire protocol:

| Method | Path | Description |
|---|---|---|
| `GET` | `/` | Root health probe (`200 OK`) |
| `GET` | `/health` | Health check |
| `GET` | `/version` | Server version (plain text) |
| `GET` | `/ready` | Readiness check with active job counts |
| `GET` | `/proof-versions` | Supported proof versions (`["V2"]`) |
| `POST` | `/k` | Extract circuit size `k` from ZKIR |
| `POST` | `/check` | Check proof preimage constraints |
| `POST` | `/prove` | Generate proof (binary `ProofPreimageVersioned` body) |
| `POST` | `/prove-tx` | Prove an unproven Midnight transaction payload end-to-end |
| `GET` | `/fetch-params/{k}` | Pre-fetch SRS parameters for circuit size `k` |
| `POST` | `/api/circuit-info` | JSON circuit analysis (`k`, rows, public inputs) |

```bash
# Docker
docker build -f Dockerfile.proof-server -t moonproof-server .
docker run -p 6300:6300 moonproof-server
```

## Build, Test & Verification

```bash
# Unified workspace gate (fmt, clippy -D warnings, tests, ledger/runtime/secret boundary checks)
just ready

# Rust workspace & 3-way differential conformance against upstream @midnight-ntwrk/compact-runtime
cargo test --workspace
just conformance

# JS/TS NAPI, WASM & SDK packages
cd packages/node && bun run build && bun test
cd packages/vm && bun run build && bun test
cd packages/sdk && bun run build && bun test

# Developer documentation site (generates CLI docs + llms.txt, validates drift, builds Rspress)
bun run docs:generate && bun run docs:check && bun run docs:build

# Deterministic LLM eval grader self-check (0/9 starter fail, 9/9 reference pass)
python3 evals/harness.py --runner starter --arms baseline
python3 evals/harness.py --runner reference --arms moonproof-full
```

Live-harness integration tests are `#[ignore]`-gated so normal `cargo test` runs offline without Docker:

```bash
moonproof dev start
cargo test --workspace -- --ignored
moonproof dev stop
```

## Documentation

- **Developer Docs & Guides:** [salamaashoush.github.io/moonproof](https://salamaashoush.github.io/moonproof/) · [`packages/docs-site/`](packages/docs-site/docs/index.mdx) (`bun run docs:dev` / `bun run docs:build:all`)
- **AI Agents, MCP & Evals:** [`packages/docs-site/docs/reference/ai-agents.md`](packages/docs-site/docs/reference/ai-agents.md) · [`evals/README.md`](evals/README.md)
- **Editor & LSP Setup:** [`editors/vscode/README.md`](editors/vscode/README.md) · [`editors/zed/README.md`](editors/zed/README.md)
- **Engineering Reference:** [`docs/RULES.md`](docs/RULES.md) · [`docs/UPSTREAM_MAP.md`](docs/UPSTREAM_MAP.md) · [`docs/VISION.md`](docs/VISION.md) · [`docs/BINARY_SIZE.md`](docs/BINARY_SIZE.md) · [`docs/ROADMAP.md`](docs/ROADMAP.md)

## Contributing & Security

- **Contributing:** See [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
- **Security Policy:** Report vulnerabilities privately via [SECURITY.md](SECURITY.md) (GitHub Security Advisories).
- **Changelog:** See [CHANGELOG.md](CHANGELOG.md).

## License

Licensed under either of:

- [MIT License](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)

at your option.
