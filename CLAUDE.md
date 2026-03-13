# Moonproof — Development Guide

## Architecture

Rust workspace with 4 crates + 2 npm packages:

- `crates/prover` — `moonproof-prover`: ProverEngine, SrsManager, wraps Midnight ZKIR v2
- `crates/proof-backend` — `moonproof-backend`: ProverBackend trait, LocalBackend (feature-gated on `local`), RemoteBackend
- `crates/proof-server` — `moonproof-server`: Axum HTTP server on port 6300, Midnight proof-server compatible
- `crates/app` — `moonproof-app`: Dioxus desktop/web GUI
- `packages/native-prover` — `@moonproof/native-prover`: NAPI-RS bindings (MoonproofProver class)
- `packages/sdk` — `@moonproof/sdk`: TypeScript SDK with LocalProvingProvider and HttpProvingProvider

## Key Dependencies

- Midnight ledger crates from `github.com/midnightntwrk/midnight-ledger.git` (branch: main)
- SRS files: BLS12-381 Filecoin ceremony params in `./srs/` directory
- NAPI-RS v3 for Node.js native bindings

## Build Commands

```bash
cargo build                                       # All Rust crates
cargo build -p moonproof-backend --features local  # With local prover
cargo run -p moonproof-server                      # HTTP proof server
cd packages/native-prover && bun run build         # NAPI native binary
cd packages/sdk && bun run build                   # TypeScript SDK
```

## SDK Provider Interface

The SDK implements `ProvingProvider` compatible with Midnight's `@midnight-ntwrk/ledger`:

```typescript
interface ProvingProvider {
  check(serializedPreimage: Uint8Array, keyLocation: string): Promise<(bigint | undefined)[]>;
  prove(serializedPreimage: Uint8Array, keyLocation: string, overwriteBindingInput?: bigint): Promise<Uint8Array>;
}
```

- `LocalProvingProvider` — in-process proving via native Rust engine
- `HttpProvingProvider` — remote proving via HTTP proof server

## Proof Server Endpoints

- `POST /prove` — Generate proof (binary ZKIR body)
- `POST /k` — Extract circuit k from ZKIR
- `POST /check` — Check proof preimage
- `GET /health` — Health check
- `GET /version` — Server version info
- `GET /ready` — Readiness check
- `GET /proof-versions` — Supported proof types
- `GET /fetch-params/:k` — Pre-fetch SRS for circuit size
- `POST /api/circuit-info` — JSON circuit analysis

## Code Standards

- Fix issues at root cause, no workarounds
- Complete solutions only, no placeholders
- Proper error handling throughout
- Use workspace dependencies when available
