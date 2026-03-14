# Moonproof

Third-party ZK proof generation toolkit for the [Midnight](https://midnight.network) blockchain.

Drop-in replacement for the official Midnight proof server and `@midnight-ntwrk/midnight-js-http-client-proof-provider`. Supports both remote (HTTP) and local (native) proof generation.

> **Note:** This is an independent, community project — not affiliated with or endorsed by Midnight Network.

## Components

| Crate / Package | Description |
|---|---|
| `crates/prover` | Core proof engine (`moonproof-prover`) — ZKIR v2 pipeline, built-in ZSwap/Dust key resolution |
| `crates/proof-backend` | `ProverBackend` trait with local and remote implementations |
| `crates/proof-server` | HTTP proof server (port 6300), 100% compatible with the Midnight proof-server protocol |
| `crates/app` | Dioxus desktop/web GUI |
| `packages/native-proof` | `@moonproof/native-proof` — NAPI-RS native bindings + WASM (wasm32-wasip1-threads) |
| `packages/sdk` | `@moonproof/sdk` — TypeScript SDK, drop-in for `@midnight-ntwrk/midnight-js-http-client-proof-provider` |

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

```bash
# Native prover tests
cd packages/native-proof && bun test

# SDK tests
cd packages/sdk && bun test
```

## License

MIT
