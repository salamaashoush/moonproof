# Midnight Proof App

Cross-platform ZK proof generation for the Midnight blockchain.

## Components

| Crate / Package | Description |
|---|---|
| `crates/prover` | Core proof engine (`midnight-prover-core`) wrapping midnight-zk |
| `crates/proof-backend` | `ProverBackend` trait with `LocalBackend` and `RemoteBackend` |
| `crates/proof-server` | HTTP proof server (port 6300), compatible with Midnight proof-server protocol |
| `crates/app` | Dioxus desktop/web GUI |
| `packages/midnight-prover` | `@midnight-ntwrk/prover-sdk` — NAPI-RS bindings for Node.js + WASM |

## Prerequisites

- Rust toolchain (edition 2021)
- Node.js >= 18 (for NAPI SDK)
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

# Build NAPI native binary
cd packages/midnight-prover && npm run build:native

# Build WASM target
cd packages/midnight-prover && npm run build:wasm
```

## Run

```bash
# HTTP proof server (port 6300)
cargo run --release -p midnight-proof-server

# Dioxus desktop app
cd crates/app && dx serve
```

## Test

```bash
# NAPI SDK tests
cd packages/midnight-prover && bun test
```

## License

MIT
