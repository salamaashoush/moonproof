---
title: HTTP Proof Server API
description: Protocol-compatible Midnight HTTP proof server backed by native Rust moonproof-prover with 32-circuit LRU key caching, single-flight ZSwap/DUST caching, and Halo2 SRS prefetching.
---

# HTTP Proof Server API

Moonproof ships a drop-in, wire-compatible replacement for the official Midnight proof server (default port `6300`), powered directly by the native Rust `moonproof-prover` Halo2/ZKIR engine. Run it locally via `moonproof prove serve`, launch the standalone `moonproof-server` binary, or deploy the multi-arch container image.

## Starting the proof server

```bash title="Shell"
# Start via the moonproof CLI with concurrency and body-size tuning
moonproof prove serve --bind 0.0.0.0:6300 --max-concurrent 4 --body-limit-bytes 268435456

# Pre-warm Halo2 SRS parameters across every [contracts.*] zkir/*.zkir in parallel
moonproof prove warm

# Pre-fetch Halo2 SRS parameters for a single circuit exponent k (0..=25)
moonproof prove fetch-params 14

# Run the published container image
docker run -p 6300:6300 ghcr.io/salamaashoush/moonproof-server:latest
```

- **`--max-concurrent <n>`:** Limits in-flight proving jobs (defaults to `num_cpus`, minimum `1`). Requests above capacity queue and increment `jobsPending` on `/ready`.
- **`--body-limit-bytes <bytes>`:** Maximum HTTP request body size (defaults to `256 MiB` / `268435456` bytes so large `ProvingKeyMaterial` blobs upload cleanly).

## `ProverEngine` caching internals

Both `moonproof-server` and in-process `moonproof-prover` share one `ProverEngine` architecture tuned for multi-circuit contracts:

- **32-circuit LRU `ParsedCircuitCache`:** Caches parsed ZKIR v2/v3 IR and initialized Halo2 prover/verifier keys in memory (default capacity `32`, configurable via `MOONPROOF_PROVER_KEY_CACHE_SIZE`), alongside a 64-entry parsed-IR cache for `/check`. This eliminates the continuous thrashing of upstream `midnight-transient-crypto`'s 5-entry `PK_CACHE`, which otherwise re-decompresses 22–43 MiB proving keys on every 6th circuit in multi-contract workloads.
- **4-slot single-flight ZSwap & DUST cache:** Resolves and caches built-in `midnight/zswap/spend`, `midnight/zswap/output`, `midnight/zswap/sign`, and `midnight/dust/spend` proving keys once per process via `tokio::sync::OnceCell` with zero repeated disk reads or SHA-256 re-verification.
- **Halo2 SRS cache (`$MIDNIGHT_PP`):** Downloads SRS parameters on demand and caches them under `$MIDNIGHT_PP` (falling back to `$XDG_CACHE_HOME/midnight/zk-params`, `~/.cache/midnight/zk-params`, or `%LOCALAPPDATA%\midnight\zk-params` on Windows). Running `moonproof prove warm` walks every `[contracts.*]` `zkir/*.zkir` file, deduplicates by `k`, and parallel-fetches each required Halo2 SRS file to cut cold-start latency.

## HTTP endpoints

All 11 routes implement the Midnight proof-server HTTP protocol:

| Method | Path | Request | Response |
| --- | --- | --- | --- |
| `GET` | `/` | Empty | `200 OK` JSON `{"status":"ok","timestamp":"<ISO8601>"}` (root health alias) |
| `GET` | `/health` | Empty | `200 OK` JSON `{"status":"ok","timestamp":"<ISO8601>"}` |
| `GET` | `/version` | Empty | `text/plain` server version string |
| `GET` | `/ready` | Empty | JSON `{"status":"ok"\|"busy","jobsProcessing":N,"jobsPending":N,"jobCapacity":N,"timestamp":"<ISO8601>"}`; `200 OK` when ready, `503 Service Unavailable` when `jobsPending > 0 && jobsProcessing >= jobCapacity` |
| `GET` | `/proof-versions` | Empty | `text/plain` literal `"[\"V2\"]"` |
| `POST` | `/k` | Binary tagged `IrSource` (ZKIR v2 or v3) | `text/plain` decimal `k` exponent |
| `POST` | `/check` | Binary tagged `(ProofPreimageVersioned, Option<WrappedIr>)` | Binary tagged `Vec<Option<u64>>` (public input skip sequence) without full proof generation |
| `POST` | `/prove` | Binary tagged `(ProofPreimageVersioned, Option<ProvingKeyMaterial>, Option<Fr>)` | Binary tagged `ProofVersioned` (`ProofVersioned::V2(Proof)`) |
| `POST` | `/prove-tx` | Binary tagged `ProveTxInput` (`(Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>, HashMap<String, ProvingKeyMaterial>)`) | Binary tagged `ProveTxOutput` (`Transaction<Signature, ProofMarker, PedersenRandomness, InMemoryDB>`) |
| `GET` | `/fetch-params/{k}` | Path `k` (`0..=25`; `400 Bad Request` if `k > 25`) | `text/plain` `"success"` after caching Halo2 SRS parameters |
| `POST` | `/api/circuit-info` | JSON `{"zkir":"<json string>"}` | JSON `{"k": <u8>, "rows": <usize>}` (or `400 Bad Request` with `{"error": "..."}`) |

## CLI proving subcommands (`moonproof prove`)

Every HTTP route has a matching native CLI subcommand under `moonproof prove` (11 subcommands total):

| Subcommand | Description |
| --- | --- |
| `moonproof prove preimage` | Prove a binary `ProofPreimageVersioned` (`--in`, `--keys`, `--binding-input`) or raw HTTP `--wire` 3-tuple (`POST /prove`). |
| `moonproof prove tx` | Prove every preimage of an unproven transaction payload (`POST /prove-tx`). |
| `moonproof prove check` | Check preimage constraints (`--in` + `--ir`, or raw `--wire` 2-tuple) without full proof generation (`POST /check`). |
| `moonproof prove k` | Extract circuit size exponent `k` from a binary payload (`POST /k`). |
| `moonproof prove fetch-params <k>` | Pre-fetch and cache Halo2 SRS parameters for exponent `k` (`GET /fetch-params/{k}`). |
| `moonproof prove warm [contracts...]` | Walk `[contracts.*]` `zkir/*.zkir`, deduplicate by `k`, and parallel-fetch Halo2 SRS files. |
| `moonproof prove circuit-info --ir <file>` | Return JSON `{"k", "rows"}` analysis for a ZKIR JSON file (`POST /api/circuit-info`). |
| `moonproof prove version` | Print prover engine version (`GET /version`). |
| `moonproof prove versions` | Print supported proof versions (`GET /proof-versions`). |
| `moonproof prove health` | Run a one-shot prover health check (`GET /health`). |
| `moonproof prove serve` | Run the HTTP proof server in-process (`--bind`, `--max-concurrent`, `--body-limit-bytes`). |

## Client & `@moonproof/sdk` proof providers

Configure an HTTP proof server in `moonproof.toml`:

```toml title="moonproof.toml"
[networks.localdev]
proof_server_url = "http://127.0.0.1:6300"
```

`@moonproof/sdk` exports five composable TypeScript/JavaScript proof providers:

| Provider | Transport / Use case |
| --- | --- |
| `httpClientProofProvider` | Drop-in replacement for `@midnight-ntwrk/midnight-js-http-client-proof-provider` targeting any Midnight HTTP proof server. |
| `localProofProvider` | In-process native Rust proving via `@moonproof/node` with zero external proof server process. |
| `cliProofProvider` | Subprocess proving through the local `moonproof prove` CLI binary over binary stdio (`--wire -`). |
| `appProofProvider` | Companion-app proving routed through the local Moonproof desktop or mobile app bridge. |
| `FallbackProofProvider` | Chains multiple `ProvingProvider` instances (for example, local native proving with remote HTTP fallback). |

```ts title="src/prover.ts"
import {
  httpClientProofProvider,
  localProofProvider,
  cliProofProvider,
  appProofProvider,
  FallbackProofProvider,
  LocalProvingProvider,
  HttpProvingProvider,
} from "@moonproof/sdk";

const remote = httpClientProofProvider("http://127.0.0.1:6300", zkConfigProvider);
const local = localProofProvider(zkConfigProvider);
const cli = cliProofProvider(zkConfigProvider);
const app = appProofProvider(zkConfigProvider);

const resilient = new FallbackProofProvider([
  new LocalProvingProvider(),
  new HttpProvingProvider("http://127.0.0.1:6300"),
]);
```

When the first provider throws or times out, `FallbackProofProvider` advances to the next entry in order and returns the first valid `Proof` bytes.
