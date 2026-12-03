---
title: HTTP Proof Server API
description: Protocol-compatible Midnight HTTP proof server backed by native Rust moonproof-prover with automatic ZSwap/DUST key resolution and Halo2 SRS caching.
---

# HTTP Proof Server API

Moonproof ships a drop-in, wire-compatible replacement for the official Midnight proof server (default port `6300`), powered directly by the native Rust `moonproof-prover` Halo2/ZKIR engine. Run it locally via the CLI or deploy the multi-arch container image.

## Starting the proof server

```bash title="Shell"
# Start via the moonproof CLI
moonproof prove serve --bind 0.0.0.0:6300

# Pre-warm Halo2 SRS parameters (for circuit size k) or project proving keys
moonproof prove fetch-params 14
moonproof prove warm

# Run the published container image
docker run -p 6300:6300 ghcr.io/salamaashoush/moonproof-server:latest
```

### Automatic key & SRS resolution

Both the HTTP proof server and local `moonproof-prover` automatically fetch and cache:
- **ZSwap & DUST system keys:** `midnight/zswap/spend`, `midnight/zswap/output`, `midnight/zswap/sign`, and `midnight/dust/spend`.
- **Halo2 SRS parameters:** Downloaded on demand for any required circuit exponent `k` and cached locally for offline reuse.

## HTTP endpoints

All 11 routes implement the Midnight proof-server HTTP protocol:

| Method | Path | Description |
| --- | --- | --- |
| `GET` | `/` | Root health probe (`200 OK`). |
| `GET` | `/health` | Health status check. |
| `GET` | `/version` | Proof server version string (plain text). |
| `GET` | `/ready` | Readiness check with active job status. |
| `GET` | `/proof-versions` | Supported proof format versions (JSON array). |
| `POST` | `/k` | Extract Halo2 circuit size exponent `k` from a ZKIR payload. |
| `POST` | `/check` | Check proof preimage constraints without full proof generation. |
| `POST` | `/prove` | Generate a ZK proof from a binary `ProofPreimageVersioned` body. |
| `POST` | `/prove-tx` | Prove an unproven Midnight transaction payload end-to-end. |
| `GET` | `/fetch-params/{k}` | Pre-fetch and cache Halo2 SRS parameters for domain exponent `k`. |
| `POST` | `/api/circuit-info` | Return JSON circuit analysis (`k`, rows, public inputs, constraints). |

## Client configuration

Point any `moonproof.toml` network preset or `@moonproof/sdk` client at your proof server:

```toml title="moonproof.toml"
[networks.localdev]
proof_server_url = "http://127.0.0.1:6300"
```

```ts title="src/prover.ts"
import { httpClientProofProvider } from "@moonproof/sdk";

const provider = httpClientProofProvider("http://127.0.0.1:6300", zkConfigProvider);
```
