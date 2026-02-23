# Midnight Proof App — Development Guide

## Architecture

Rust workspace with 4 crates + 1 NAPI npm package:

- `crates/prover` — `midnight-prover-core`: ProverEngine, SrsManager, wraps midnight-zk
- `crates/proof-backend` — ProverBackend trait, LocalBackend (feature-gated on `local`), RemoteBackend
- `crates/proof-server` — Axum HTTP server on port 6300, Midnight proof-server compatible
- `crates/app` — Dioxus desktop/web GUI
- `packages/midnight-prover` — `@midnight-ntwrk/prover-sdk` NAPI bindings (MidnightProver class)

## Key Dependencies

- midnight-zk crates from `ssh://git@github.com/midnightntwrk/midnight-zk.git` (branch: next)
- SRS files: BLS12-381 Filecoin ceremony params in `./srs/` directory
- NAPI-RS v3 for Node.js native bindings

## Build Commands

```bash
cargo build                                    # All Rust crates
cargo build -p proof-backend --features local  # With local prover
cargo run -p midnight-proof-server             # HTTP proof server
cd packages/midnight-prover && npm run build   # NAPI native binary
```

## Proof Server Endpoints

- `POST /prove` — Generate proof (binary ZKIR body)
- `POST /api/prove` — JSON proof generation
- `POST /api/verify` — JSON verification
- `GET /health` — Health check
- `GET /ready` — Readiness (SRS loaded)

## Code Standards

- Fix issues at root cause, no workarounds
- Complete solutions only, no placeholders
- Proper error handling throughout
- Use workspace dependencies when available
