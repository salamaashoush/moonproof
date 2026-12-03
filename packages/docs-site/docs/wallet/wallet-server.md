---
title: HTTP Wallet Server
description: Run a continuously synced headless Midnight wallet host over JSON HTTP for backend services, credential issuers, relayers, and CI automation.
---

# HTTP Wallet Server

Backend services such as credential issuers, relayers, payment processors, and CI bots often need to hold and spend NIGHT or DUST without embedding the Rust wallet stack in their own process. Moonproof provides a continuously synced HTTP wallet host in `crates/wallet-server`, runnable either through `moonproof wallet serve` or as the standalone `moonproof-wallet-server` binary.

## Reliability and concurrency model

The server hosts one unlocked wallet behind a concurrency-safe `WalletHost` handle:

| Property | Behavior |
| --- | --- |
| Serialized spends and syncs | Every state-mutating operation (`transfer`, `register-dust`, `tx/balance`) and every background sync round acquires `submit_lock`. Two concurrent spend requests can never select the same UTXOs or DUST coins. |
| Non-blocking reads | Read endpoints (`/v1/wallet`, `/v1/balance`, `/v1/sync`) clone the latest in-memory watch cell without waiting on `submit_lock`. |
| Perpetual delta sync | A background loop drains new chain ticks from the current watermark on a fixed interval (default `3s`). Failed rounds mark `/ready` unhealthy (`503`) and retry with jittered exponential backoff (`1s` to `120s`) until recovery. |
| Crash-safe `redb` checkpoints | The wallet facade checkpoints atomically to a `redb` snapshot database after syncs, spends, and graceful `Ctrl-C` shutdown. |
| Chain-reset recovery | Snapshots carry the node's genesis hash (`chain_id`). If the chain resets behind the same network name at startup or mid-run, the host reconnects, discards the stale snapshot, and replays from genesis. |
| Failure reservation release | Every submitted transaction is followed past its caller wait stage. If the node excludes a transaction, or if a transaction expires past its TTL or partially fails, the host releases unspent coin and UTXO reservations automatically. |

## Starting the server

### Via the Moonproof CLI (`moonproof wallet serve`)

Use the CLI subcommand when managing keystores and networks through `moonproof.toml` or your user config:

```bash title="Shell"
# Headless startup using MOONPROOF_WALLET_PASSWORD and bearer auth
export MOONPROOF_WALLET_PASSWORD="example-vault-password"
export BLOCKFROST_PROJECT_ID_PREPROD="your-blockfrost-preprod-id"

moonproof wallet serve \
  --wallet dev \
  --network preprod \
  --bind 127.0.0.1:6310 \
  --token "example-bearer-token-value" \
  --sync-interval 3s
```

| CLI Flag | Default | Description |
| --- | --- | --- |
| `--wallet <NAME>` | `[wallet] default_wallet` | Keystore name to unlock and host. |
| `--network <NAME>` | `default_network` | Network preset or custom `[networks.<name>]` entry. |
| `--bind <HOST:PORT>` | `127.0.0.1:6310` | Socket bind address. Defaults to loopback for safety. |
| `--token <SECRET>` | None | Bearer token required on every route. Also read from `MOONPROOF_WALLET_SERVER_TOKEN`. |
| `--sync-interval <DURATION>` | `3s` | Delay between background delta-sync rounds (e.g. `3s`, `10s`, `1m`). |

### Via the standalone `moonproof-wallet-server` binary

For containers and sidecar deployments, `moonproof-wallet-server` configures everything through environment variables:

| Environment Variable | Required | Default | Description |
| --- | --- | --- | --- |
| `MOONPROOF_KEYSTORE_PATH` | Yes | None | Path to the encrypted Moonproof keystore JSON file. |
| `MOONPROOF_WALLET_PASSWORD` | Yes | None | Password to decrypt the keystore at startup. |
| `MOONPROOF_NETWORK` | Either preset or custom URLs | None | Built-in preset (`localdev`, `localdev-emulator`, `preview`, `preprod`, `mainnet`). |
| `MOONPROOF_NODE_WS` | When `MOONPROOF_NETWORK` is unset | None | Custom Midnight node WebSocket URL. |
| `MOONPROOF_INDEXER_HTTP` | When `MOONPROOF_NETWORK` is unset | None | Custom Midnight indexer HTTP GraphQL URL. |
| `MOONPROOF_CHAIN_KIND` | No | `localdev` | Chain family label when using custom endpoints. |
| `MOONPROOF_WALLET_SERVER_ADDR` | No | `127.0.0.1:6310` | Bind address (`host:port`). |
| `MOONPROOF_WALLET_SERVER_TOKEN` | No | None | Bearer token enforced on all routes. |
| `MOONPROOF_WALLET_DB` | No | `<keystore dir>/<stem>.host.redb` | Path to the `redb` snapshot database. |
| `MOONPROOF_WALLET_SYNC_INTERVAL_SECS` | No | `3` | Seconds between background delta-sync rounds. |

```bash title="Shell"
export MOONPROOF_KEYSTORE_PATH="/run/secrets/issuer.json"
export MOONPROOF_WALLET_PASSWORD="example-vault-password"
export MOONPROOF_NETWORK="preprod"
export BLOCKFROST_PROJECT_ID_PREPROD="your-blockfrost-preprod-id"
export MOONPROOF_WALLET_SERVER_ADDR="127.0.0.1:6310"
export MOONPROOF_WALLET_SERVER_TOKEN="example-bearer-token-value"
export MOONPROOF_WALLET_DB="/var/lib/moonproof/issuer.host.redb"
export MOONPROOF_WALLET_SYNC_INTERVAL_SECS="5"

moonproof-wallet-server
```

## Authentication and error envelopes

When `--token` or `MOONPROOF_WALLET_SERVER_TOKEN` is configured, every route (including `/health` and `/ready`) requires an `Authorization: Bearer <token>` header. The middleware verifies the token with a constant-time byte comparison and returns `401 Unauthorized` on mismatch.

:::warning
Always keep the server bound to `127.0.0.1` or an isolated internal network, and set a high-entropy bearer token before exposing the port beyond localhost. Every spending endpoint signs and broadcasts live transactions.
:::

All errors use a structured JSON envelope: `{"error": "<message>", "kind": "<kind>"}`.

| HTTP Status | `kind` | Meaning |
| --- | --- | --- |
| `400` | `bad_request` | Invalid JSON fields, zero amount, bad hex/base64, unknown `wait` stage, or invalid encoding count. |
| `401` | `unauthorized` | Missing or invalid `Authorization: Bearer <token>` header. |
| `422` | `unprocessable` | Insufficient wallet balance or invalid transfer parameters. |
| `502` | `chain_rejected` | The Midnight node rejected the submitted transaction. |
| `503` | N/A (`HostHealth`) | Returned by `GET /ready` while the background sync loop is degraded. |
| `500` | `internal` | Unexpected host or serialization failure. |

## HTTP API reference (14 routes)

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/` | Service banner (`{"service": "moonproof-wallet-server"}`). |
| `GET` | `/health` | Process liveness and current UTC timestamp. |
| `GET` | `/ready` | Sync-loop readiness (`200` when synced, `503` while degraded). |
| `GET` | `/version` | Plain-text crate version string. |
| `GET` | `/v1/wallet` | Network metadata, NIGHT and shielded addresses, and hex public keys. |
| `GET` | `/v1/balance` | Available and pending NIGHT, DUST, and shielded balances plus sync summary. |
| `GET` | `/v1/sync` | Detailed per-sub-wallet sync progress and host health object. |
| `POST` | `/v1/sync/now` | Wakes the background sync loop to run a delta round immediately. |
| `POST` | `/v1/transfer` | Builds, proves in-process, signs, and submits a token transfer. |
| `POST` | `/v1/register-dust` | Registers unregistered NIGHT UTXOs for DUST fee generation. |
| `POST` | `/v1/tx/balance` | Balances and seals a proven unbound contract transaction (`WalletProvider.balanceTx`). |
| `POST` | `/v1/tx/submit` | Submits a finalized transaction hex payload (`MidnightProvider.submitTx`). |
| `POST` | `/v1/sign` | Produces an off-chain signature over text, hex, or base64 bytes. |
| `POST` | `/v1/verify` | Verifies an off-chain signature against a verifying key. |

### Liveness, readiness, and wallet inspection

```bash title="Shell"
AUTH="Authorization: Bearer example-bearer-token-value"

# 1. Check readiness (200 OK when synced, 503 while degraded)
curl -sS -H "$AUTH" http://127.0.0.1:6310/ready

# 2. Fetch wallet addresses and keys
curl -sS -H "$AUTH" http://127.0.0.1:6310/v1/wallet

# 3. Read current balances and sync watermark
curl -sS -H "$AUTH" http://127.0.0.1:6310/v1/balance

# 4. Trigger an immediate delta sync round
curl -sS -X POST -H "$AUTH" http://127.0.0.1:6310/v1/sync/now
```

Example responses:

```json title="GET /ready"
{
  "synced": true,
  "last_sync_age_ms": 1420,
  "sync_rounds": 18,
  "consecutive_failures": 0,
  "last_error": null,
  "chain_id": "0x8a3f..."
}
```

```json title="GET /v1/wallet"
{
  "network": "preprod",
  "chain_kind": "preprod",
  "night_address": "mn_addr_preprod1...",
  "shielded_address": "mn_shield-addr_preprod1...",
  "coin_public_key_hex": "...",
  "encryption_public_key_hex": "...",
  "verifying_key_hex": "..."
}
```

```json title="GET /v1/balance"
{
  "night": { "available": "50000000000", "pending": "0" },
  "dust": { "available": "1250000000000000" },
  "shielded": {
    "NIGHT": { "available": "0", "pending": "0" }
  },
  "sync": {
    "applied": 4210,
    "highest": 4210,
    "connected": true,
    "strictly_complete": true
  }
}
```

`GET /v1/sync` returns `{ "shielded": ..., "unshielded": ..., "dust": ..., "strictly_complete": true, "host": { ... } }`, and `POST /v1/sync/now` returns `{ "status": "scheduled" }`.

### Transfers and DUST registration

`POST /v1/transfer` accepts `to` (Bech32m address), `amount` (positive integer or decimal string in atomic units, where `1 NIGHT = 1,000,000` STARs), optional `token` (defaults to `"NIGHT"`), and optional `wait` (`"submitted"`, `"in-block"` default, or `"finalized"`).

`POST /v1/register-dust` accepts an optional `{ "wait": "submitted" | "in-block" | "finalized" }` body. Both routes return a submission event object.

```bash title="Shell"
# Send 1 NIGHT (1,000,000 STARs) and wait for block inclusion
curl -sS -X POST http://127.0.0.1:6310/v1/transfer \
  -H "$AUTH" \
  -H "Content-Type: application/json" \
  -d '{
    "to": "mn_addr_preprod1...",
    "amount": "1000000",
    "token": "NIGHT",
    "wait": "in-block"
  }'

# Register unregistered NIGHT UTXOs for DUST generation
curl -sS -X POST http://127.0.0.1:6310/v1/register-dust \
  -H "$AUTH" \
  -H "Content-Type: application/json" \
  -d '{"wait": "finalized"}'
```

```json title="Submission event response"
{
  "tx_hash": "0x91e4...",
  "stage": "in-block",
  "block_hash": "0x3c10...",
  "block_height": 4215
}
```

### Contract transaction balancing and submission

Services running `midnight-js` or custom contract layers can delegate `WalletProvider.balanceTx` and `MidnightProvider.submitTx` to the wallet host:

- `POST /v1/tx/balance`: Takes `{ "proven_tx_hex": "...", "ttl_ms": 1765000000000 }` (`ttl_ms` is optional Unix milliseconds). Closes shielded/unshielded imbalances, adds DUST fees, reserves spent coins under `submit_lock`, and returns `{ "balanced_tx_hex": "..." }`.
- `POST /v1/tx/submit`: Takes `{ "finalized_tx_hex": "...", "wait": "in-block" }`. Submits the finalized bytes without blocking `submit_lock` (coins were reserved at balance time) and returns a submission event. If the node rejects or excludes the transaction, the host releases its reservations immediately.

```bash title="Shell"
BALANCED=$(curl -sS -X POST http://127.0.0.1:6310/v1/tx/balance \
  -H "$AUTH" \
  -H "Content-Type: application/json" \
  -d '{"proven_tx_hex": "0x..."}' | jq -r '.balanced_tx_hex')

curl -sS -X POST http://127.0.0.1:6310/v1/tx/submit \
  -H "$AUTH" \
  -H "Content-Type: application/json" \
  -d "{\"finalized_tx_hex\": \"$BALANCED\", \"wait\": \"finalized\"}"
```

### Off-chain signing and verification

`POST /v1/sign` and `POST /v1/verify` accept **exactly one** payload field: `payload_text`, `payload_hex` (optional `0x` prefix), or `payload_base64`.

```bash title="Shell"
# Sign a UTF-8 message
curl -sS -X POST http://127.0.0.1:6310/v1/sign \
  -H "$AUTH" \
  -H "Content-Type: application/json" \
  -d '{"payload_text": "issue-credential:42"}'
```

```json title="POST /v1/sign response"
{
  "data_hex": "69737375652d63726564656e7469616c3a3432",
  "signature_hex": "...",
  "verifying_key_hex": "...",
  "scheme": "schnorr_bip340"
}
```

Pass the returned `signature_hex`, `verifying_key_hex`, and optional `scheme` (`"schnorr_bip340"` default or `"ecdsa_secp256k1_sha256"`) to `POST /v1/verify`:

```bash title="Shell"
curl -sS -X POST http://127.0.0.1:6310/v1/verify \
  -H "$AUTH" \
  -H "Content-Type: application/json" \
  -d '{
    "payload_text": "issue-credential:42",
    "signature_hex": "...",
    "verifying_key_hex": "...",
    "scheme": "schnorr_bip340"
  }'
# Response: {"valid": true}
```

## Related guides

- [Wallets, Faucet & Networks](/guides/wallets-and-networks) for creating encrypted keystores and setting Blockfrost credentials.
- [Deployment & Contracts](/guides/deployment-and-contracts) for piped `moonproof tx` workflows.
