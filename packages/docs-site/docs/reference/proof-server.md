# HTTP Proof Server API

Moonproof ships a drop-in, protocol-compatible replacement for the official Midnight proof server (default port `6300`), powered directly by the native Rust `moonproof-prover` engine.

## Starting the proof server

```bash
# Via the moonproof CLI
moonproof prove serve --bind 0.0.0.0:6300

# Pre-warm Halo2 SRS parameters (for circuit size k) or contract proving keys
moonproof prove fetch-params 14
moonproof prove warm

# Or via Docker
docker build -f Dockerfile.proof-server -t moonproof-server .
docker run -p 6300:6300 moonproof-server
```

### Built-in key & SRS resolution

Both the HTTP proof server and native prover automatically fetch and cache:
- **ZSwap & DUST system keys** (`midnight/zswap/spend`, `midnight/zswap/output`, `midnight/zswap/sign`, `midnight/dust/spend`)
- **Halo2 SRS parameters** for any required circuit exponent `k`

## HTTP endpoints

All routes match the official Midnight proof-server wire protocol:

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

Point any Midnight dApp, `@moonproof/sdk`, or `moonproof.toml` network preset at your proof server:

```toml
[networks.localdev]
proof_server_url = "http://127.0.0.1:6300"
```

```ts
import { httpClientProofProvider } from "@moonproof/sdk";

const provider = httpClientProofProvider("http://127.0.0.1:6300", zkConfigProvider);
```
