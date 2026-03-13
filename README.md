# Moonproof

Third-party ZK proof generation toolkit for the [Midnight](https://midnight.network) blockchain.

Moonproof provides a desktop app, HTTP proof server, and Node.js SDK for generating zk-SNARK proofs compatible with Midnight's Compact smart contract language.

> **Note:** This is an independent, community project — not affiliated with or endorsed by Midnight Network.

## Components

| Crate / Package | Description |
|---|---|
| `crates/prover` | Core proof engine (`moonproof-prover`) wrapping the Midnight ZKIR v2 pipeline |
| `crates/proof-backend` | `ProverBackend` trait with local and remote implementations |
| `crates/proof-server` | HTTP proof server (port 6300), compatible with the Midnight proof-server protocol |
| `crates/app` | Dioxus desktop/web GUI |
| `packages/native-prover` | `@moonproof/native-prover` — NAPI-RS bindings for Node.js + WASM |
| `packages/sdk` | `@moonproof/sdk` — TypeScript SDK with local and remote proving providers |

## SDK

The `@moonproof/sdk` package provides two proving providers compatible with the Midnight JS SDK's `ProvingProvider` interface:

```typescript
import { LocalProvingProvider, HttpProvingProvider } from "@moonproof/sdk";

// Local proving — runs the Rust prover in-process via native bindings
const local = new LocalProvingProvider();

// Remote proving — delegates to a Moonproof or Midnight proof server
const remote = new HttpProvingProvider("http://localhost:6300");

// Both implement the same ProvingProvider interface
const proof = await local.prove(serializedPreimage, "circuit-id");
```

## Prerequisites

- Rust toolchain (edition 2021)
- Node.js >= 18 (for the SDK)
- Bun (for building/testing the SDK)
- SRS parameters: download `bls_filecoin_2p19` into `./srs/`

```bash
mkdir -p srs
curl -L -o srs/bls_filecoin_2p19 \
  https://midnight-s3-fileshare-dev-eu-west-1.s3.eu-west-1.amazonaws.com/bls_filecoin_2p19
```

## Build

```bash
# Build all Rust crates
cargo build --release

# Build native prover (NAPI binary)
cd packages/native-prover && bun run build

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

## Test

```bash
# Native prover tests
cd packages/native-prover && bun test

# SDK tests
cd packages/sdk && bun test
```

## License

MIT
