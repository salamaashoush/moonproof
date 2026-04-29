# Moonproof

Third-party ZK proof generation toolkit for the [Midnight](https://midnight.network) blockchain.

Drop-in replacement for the official Midnight proof server and `@midnight-ntwrk/midnight-js-http-client-proof-provider`. Supports both remote (HTTP) and local (native) proof generation.

> **Note:** This is an independent, community project — not affiliated with or endorsed by Midnight Network.

## Components

| Crate / Package | Description |
|---|---|
| `crates/cli` | `moonproof` — single-binary CLI: project scaffolding, harness lifecycle, encrypted keystore + OS keychain caching, wallet (balance/transfer/register-dust/account), faucet, toolchain pinning, layered XDG config, doctor diagnostics |
| `crates/prover` | Core proof engine (`moonproof-prover`) — ZKIR v2 pipeline, built-in ZSwap/Dust key resolution, `EngineProvingProvider` adapter |
| `crates/proof-backend` | `ProverBackend` trait with local and remote implementations |
| `crates/proof-server` | HTTP proof server (port 6300), 100% compatible with the Midnight proof-server protocol |
| `crates/indexer-client` | Rust port of `@midnight-ntwrk/midnight-js-indexer-public-data-provider` — GraphQL v4 (28 queries + 2 mutations) + 9 WebSocket subscriptions |
| `crates/node-client` | Rust port of `@midnight-ntwrk/wallet-sdk-node-client` — Substrate RPC submission to midnight-node |
| `crates/wallet` | Native Rust port of `@midnight-ntwrk/wallet-sdk-*` — HD derivation, balancer, Bech32m addresses, unshielded + shielded + dust sub-wallets, facade orchestrator |
| `crates/runtime` | Rust port of `@midnight-ntwrk/midnight-js-contracts` — Compact contract deploy/call/maintenance + sync driver, ships hand-written executables for counter / mint / vault / registry contracts |
| `crates/keystore` | Argon2id + AES-256-GCM keystore format with OS-keychain bridges (macOS Keychain Access / Linux Secret Service / Windows Credential Manager) |
| `crates/test-fixtures` | Shared integration-test helpers (endpoint resolution + reachability gating) + vendored Compact contract fixtures (counter, mint, vault, registry) |
| `crates/app` | Dioxus desktop GUI for the proof server (history, requests, settings) |
| `packages/native-proof` | `@moonproof/native-proof` — NAPI-RS native bindings + WASM (wasm32-wasip1-threads) |
| `packages/sdk` | `@moonproof/sdk` — TypeScript SDK, drop-in for `@midnight-ntwrk/midnight-js-http-client-proof-provider` |

## 60-second story

```bash
# 1. install (verifies the binary's minisign signature before extracting)
curl -sSfL https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh | sh

# 2. scaffold a project + bring up the harness
moonproof init my-counter
cd my-counter
moonproof dev start

# 3. encrypted keystore + funding
moonproof wallet new dev
moonproof faucet --keystore dev      # 50000 NIGHT + auto-DUST registration

# 4. day-to-day operations
moonproof wallet balance --keystore dev
moonproof wallet transfer <addr> <amount> --keystore dev
moonproof wallet register-dust --keystore dev   # for fresh NIGHT UTXOs

# 5. diagnostics + teardown
moonproof doctor
moonproof dev stop
```

## SDK

The `@moonproof/sdk` exports drop-in factory functions matching the official Midnight API:

```typescript
// Drop-in replacement — just change the import
// Before: import { httpClientProofProvider } from "@midnight-ntwrk/midnight-js-http-client-proof-provider";
import { httpClientProofProvider } from "@moonproof/sdk";

// Transaction-level proving (used by deployContract / findDeployedContract)
const proofProvider = httpClientProofProvider(url, zkConfigProvider);
const provenTx = await proofProvider.proveTx(unprovenTx);

// Circuit-level proving
import { httpClientProvingProvider } from "@moonproof/sdk";
const provingProvider = httpClientProvingProvider(url, zkConfigProvider);
const proof = await provingProvider.prove(serializedPreimage, "circuit-id");
```

### Local native proving

```typescript
import { localProofProvider, localProvingProvider } from "@moonproof/sdk";

// Transaction-level (same interface as httpClientProofProvider)
const proofProvider = localProofProvider(zkConfigProvider);

// Circuit-level (same interface as httpClientProvingProvider)
const provingProvider = localProvingProvider(zkConfigProvider);
```

### Fallback mode

```typescript
import {
  FallbackProofProvider,
  localProvingProvider,
  httpClientProvingProvider,
  createProofProvider,
} from "@moonproof/sdk";

// Try local first, fall back to remote on failure
const provingProvider = new FallbackProofProvider(
  localProvingProvider(zkConfigProvider),
  httpClientProvingProvider(url, zkConfigProvider),
);
const proofProvider = createProofProvider(provingProvider);
```

### Built-in key resolution

Both the proof server and native prover automatically resolve ZSwap and Dust circuit keys (`midnight/zswap/spend`, `midnight/zswap/output`, `midnight/zswap/sign`, `midnight/dust/spend`) from the Midnight S3 bucket. No manual key management needed for wallet balance proofs.

## Prerequisites

- Rust toolchain (edition 2021)
- Node.js >= 18 (for the SDK)
- Bun (for building/testing the SDK)

SRS parameters are downloaded automatically on demand — no manual setup required.

## Build

```bash
# Build all Rust crates
cargo build --release

# Build native prover (NAPI binary)
cd packages/native-proof && bun run build

# Build native prover (WASM)
cd packages/native-proof && bun run build:wasm

# Build TypeScript SDK
cd packages/sdk && bun run build
```

## Run

```bash
# HTTP proof server (port 6300)
cargo run --release -p moonproof-server

# Desktop app
cargo run --release -p moonproof-app

# Docker
docker build -f Dockerfile.proof-server -t moonproof-server .
docker run -p 6300:6300 moonproof-server
```

## Proof Server API

All endpoints match the official Midnight proof-server protocol:

| Endpoint | Method | Description |
|---|---|---|
| `/prove` | POST | Generate proof (binary `ProofPreimageVersioned` body) |
| `/check` | POST | Check proof preimage constraints |
| `/k` | POST | Extract circuit size from ZKIR |
| `/health` | GET | Health check |
| `/version` | GET | Server version (plain text) |
| `/ready` | GET | Readiness check with job status |
| `/proof-versions` | GET | Supported proof versions (`["V2"]`) |
| `/fetch-params/:k` | GET | Pre-fetch SRS for circuit size |
| `/api/circuit-info` | POST | JSON circuit analysis |

## Test

### Unit tests

```bash
# All Rust crates — no network required, always green
cargo test --workspace

# Native prover tests
cd packages/native-proof && bun test

# SDK tests
cd packages/sdk && bun test
```

### Integration tests

Integration tests run against a real Midnight dev network. They're gated by `#[ignore]` so normal `cargo test` stays green without docker.

```bash
# Start a local Midnight network (midnight-node + indexer + proof-server).
# Uses the vendored docker-compose definition in harness/.
moonproof dev start

# Run integration tests
cargo test --workspace -- --ignored

# Check reachability any time
moonproof dev status

# Tear down
moonproof dev stop
```

Integration tests skip gracefully (printing a message, returning `ok`) when services aren't reachable, so running `-- --ignored` on an un-provisioned machine is safe. See `crates/test-fixtures` for the harness helpers; tests opt in by starting with:

```rust
let Some(endpoints) = moonproof_test_fixtures::require_local_dev().await else { return; };
```

The compose file and env vars live in [`harness/`](harness/) — vendored from [midnightntwrk/midnight-local-dev](https://github.com/midnightntwrk/midnight-local-dev) and self-contained, so no sibling-directory checkout is needed. The `moonproof` binary embeds the same harness spec at build time via `tools/upstream-pins.toml`, so end users don't need the harness directory cloned.

Upstream image refresh is a maintainer-only step (see `tools/sign-pin.sh` + `docs/MAINTAINERS.md` for the signed-pin update flow).

#### Environment overrides

| Variable | Default | Purpose |
|---|---|---|
| `MOONPROOF_INDEXER_URL` | `http://127.0.0.1:8088` | Indexer host (GraphQL at `/api/v4/graphql`) |
| `MOONPROOF_NODE_URL` | `http://127.0.0.1:9944` | Midnight node RPC |
| `MOONPROOF_PROOF_SERVER_URL` | `http://127.0.0.1:6300` | Proof server |

## License

MIT
