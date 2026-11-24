# Upstream → moonproof crate map

Single reference for which moonproof crate ports which upstream
package. Use this to track what's covered and where new upstream
features should land.

Three upstream sources tracked:

- **`midnight-ledger`** — Rust ledger primitives (transactions,
  storage, ZKIR, zswap, dust, onchain runtime).
- **`midnight-wallet`** — TypeScript SDK
  (`@midnightntwrk/wallet-sdk-*`).
- **`midnight-js`** — TypeScript dApp framework
  (`@midnightntwrk/midnight-js-*`).

## Version pins

moonproof builds against ledger 9 by default, the generation every live
network has run since the November 2026 hard fork; ledger 8 stays
behind the `ledger8` feature for reading pre-fork history. npm packages
moved to the `@midnightntwrk` scope with midnight-js 5 and ledger-v9.

| What | Pinned here | Where |
|---|---|---|
| ledger 9 crates | `midnight-ledger-v9` 1.0.2, zswap 9.0.1, onchain-runtime 4.0.1, coin-structure 3.0.1, transient-crypto 3.1.0, storage 3.1.0 | `Cargo.toml` (`-9` suffixed) |
| ledger 8 crates | `midnight-ledger` 8.1.3, zswap 8.1.3, onchain-runtime 3.1.2, coin-structure 2.0.2, transient-crypto 2.2.0, storage 2.0.5 | `Cargo.toml` (`-8` suffixed) |
| ZKIR | `midnight-zkir` 2.2.0 (v1/v2) and 3.2.1 (v3, as `midnight-zkir-v3`) | `Cargo.toml` |
| midnight-js | `@midnightntwrk/midnight-js-types` and `-protocol` 5.0.3 (ledger-v9 1.0.2 through `-protocol/v9`) | `packages/sdk/package.json` |
| midnight-node image | 2.1.101 | `crates/harness/src/spec.rs`, `harness/standalone.yml` |
| indexer-standalone image | 4.4.101 (serves both generations) | same |
| proof-server image | 9.0.2 | same |
| indexer GraphQL schema | v4.4.101 | `scripts/sync-indexer-schema.sh` writes `crates/indexer-client/graphql/schema.graphql` |
| compactc fork | 0.36.1-runtime-ir.1 (upstream compactc 0.36.1, language 0.28.0, runtime 0.21.0) | `crates/cli/src/toolchain/install.rs` |

The indexer image tag, the schema sync ref, and the vendored
`harness/standalone.yml` must move together: a schema newer than the
running server makes every query referencing a new field fail.

## midnight-ledger (Rust dependency)

Pulled in directly via `Cargo.toml` `[dependencies]`. moonproof does
not re-port these crates — uses them as-is.

| Upstream crate | Used by |
|---|---|
| `midnight-base-crypto` | `crates/wallet`, `crates/runtime`, `crates/prover` |
| `midnight-ledger` | `crates/wallet`, `crates/runtime`, `crates/simulator` |
| `midnight-coin-structure` | `crates/wallet`, `crates/runtime` |
| `midnight-storage` | `crates/wallet`, `crates/runtime`, `crates/simulator` |
| `midnight-onchain-runtime` | `crates/runtime`, `crates/simulator` |
| `midnight-onchain-state` | (transitively via onchain-runtime) |
| `midnight-onchain-vm` | (transitively via onchain-runtime) |
| `midnight-zkir` (v2) | `crates/prover` |
| `midnight-zkir-v3` | `crates/prover` |
| `midnight-zswap` | `crates/wallet`, `crates/runtime` |
| `midnight-transient-crypto` | `crates/wallet`, `crates/runtime`, `crates/prover` |
| `midnight-serialize` | `crates/runtime`, `crates/wallet` |

## midnight-wallet (`@midnight-ntwrk/wallet-sdk-*`)

| Upstream package | moonproof crate / module |
|---|---|
| `wallet-sdk-abstractions` | `crates/wallet/src/abstractions.rs` (NetworkId, ProtocolVersion, ProtocolVersionRange, SyncProgress, WalletSeed) |
| `wallet-sdk-address-format` | `crates/wallet/src/address.rs` |
| `wallet-sdk-hd` | `crates/wallet/src/hd.rs` |
| `wallet-sdk-shielded-wallet` | `crates/wallet/src/shielded/` |
| `wallet-sdk-unshielded-wallet` | `crates/wallet/src/unshielded/` |
| `wallet-sdk-dust-wallet` | `crates/wallet/src/dust/` |
| `wallet-sdk-facade` | `crates/wallet/src/facade/` (transfer, swap, registration, submission, sync, preview, capabilities, state) |
| `wallet-sdk-capabilities/balancer` | `crates/wallet/src/balancer/` (`CoinSelector` trait + `SmallestFirstSelector`) |
| `wallet-sdk-capabilities/proving` | `crates/wallet/src/facade/capabilities.rs` (`ProvingCapability` + `LedgerProvingCapability` + `prove_batch`) |
| `wallet-sdk-capabilities/submission` | `crates/wallet/src/facade/capabilities.rs` (`SubmissionCapability` + `NodeSubmissionCapability`) |
| `wallet-sdk-capabilities/simulation` | `crates/simulator/` (Simulator state + transitions; genesis mints follow-up #15) |
| `wallet-sdk-capabilities/pendingTransactions` | `crates/wallet/src/pending_tx.rs` (trait + `InMemoryPendingTransactionsStorage`) + disk impl in `crates/runtime/src/providers/disk_pending_tx.rs` |
| `wallet-sdk-runtime/Runtime.ts` | `crates/wallet/src/runtime/mod.rs` (`WalletRuntime` perpetual state cell over `StateCell<FacadeState>`) |
| `wallet-sdk-runtime/WalletBuilder.ts` | `crates/wallet/src/session/builder.rs` (`WalletSessionBuilder`) |
| `wallet-sdk-indexer-client` | `crates/indexer-client/` |
| `wallet-sdk-node-client` | `crates/node-client/` |
| `wallet-sdk-prover-client` | `crates/prover/` (rayon + Semaphore async pool) |
| `wallet-sdk-utilities/networking` | (covered transitively via reqwest in indexer/node clients) |

## midnight-js (`@midnight-ntwrk/midnight-js-*`)

| Upstream package | moonproof crate / module |
|---|---|
| `midnight-js-types` (provider traits) | `crates/runtime/src/providers/{proof,private_state,public_data,zk_config,logger,wallet,midnight}.rs` |
| `midnight-js-contracts` | `crates/runtime/src/{call,deploy_contract,find_deployed_contract,submit_*_tx,transaction,tx_phase,tx_interfaces,unproven_*}.rs` |
| `midnight-js-network-id` | `crates/wallet/src/abstractions.rs::NetworkId` |
| `midnight-js-utils` (hex/assertions) | `crates/utils/src/hex.rs` (`parse_hex`, `to_hex`, `is_hex`) |
| `midnight-js-protocol` | (no direct equivalent — type protocol surfaced via runtime providers) |
| `midnight-js-http-client-proof-provider` | `crates/proof-backend/src/remote.rs` (HTTP) + `crates/runtime/src/providers/proof.rs` (trait) |
| `midnight-js-fetch-zk-config-provider` | `crates/runtime/src/providers/fs_zk_config.rs` |
| `midnight-js-node-zk-config-provider` | `crates/runtime/src/providers/zk_config.rs` |
| `midnight-js-indexer-public-data-provider` | `crates/runtime/src/providers/indexer_public_data.rs` + `crates/runtime/src/providers/public_data.rs` |
| `midnight-js-level-private-state-provider` | `crates/runtime/src/providers/{disk_private_state,in_memory_private_state}.rs` |
| `midnight-js-logger-provider` | `crates/runtime/src/providers/logger.rs` |
| `midnight-js-dapp-connector-proof-provider` | `crates/dapp-bridge/` |
| `compact` (compactc fetcher) | `crates/cli/src/toolchain/install.rs` |
| `testkit-js` (`compose.yml`, `proof-server.yml`) | `crates/harness/` (bollard orchestrator) + `crates/harness::Sandbox` (per-test isolated stack) |

## Pure moonproof additions (no direct upstream)

| moonproof crate | Role |
|---|---|
| `crates/utils` | Shared primitives — `EventBus<E>`, `StateCell<T>`, `parse_hex`, `sha256` |
| `crates/config` | Layered moonproof.toml schema + resolver + contracts dependency graph |
| `crates/harness` | Programmatic node/indexer/proof-server orchestrator + `Sandbox` for tests |
| `crates/simulator` | Pure-Rust offline ledger simulator |
| `crates/codegen-core`, `codegen-rust`, `codegen-build` | Compact contract → typed Rust bindings |
| `crates/runtime-ir` | runtime-ir.cbor parser + IR types |
| `crates/keystore` | Argon2id + AES-256-GCM keystore + OS-keychain bridge |
| `crates/witness-adapters` | constant-table + JSON-line subprocess witness adapters |
| `crates/dapp-bridge` | JSON-RPC dApp ↔ wallet bridge with approval flow |
| `crates/proof-backend` | `ProverBackend` trait + Local/Remote impls |
| `crates/proof-server` | Axum HTTP proof server (Midnight wire-compatible) |
| `crates/ffi` | UniFFI bindings for the Flutter SDK |
| `packages/node-proof`, `native-wallet`, `native-runtime`, `native-indexer` | NAPI-RS bindings for Node.js |

## Streaming/broadcasting topology

All event/state plumbing routes through `crates/utils` primitives:

- **`EventBus<E>`** (broadcast): `WatchedTransactionHistoryStorage`, `dapp-bridge::ApprovalQueue`.
- **`StateCell<T>`** (watch + apply): `wallet::WalletRuntime`, `runtime::sync::Watcher`.

Zero direct `broadcast::channel` / `watch::channel` calls outside
`crates/utils`. Verify with: `rg "broadcast::channel\|watch::channel" crates/ | rg -v utils/src`

## Outstanding gaps

Tracked as live tasks in the project's task list:

- **#15** — simulator genesis mints + high-level `Simulator` driver
- **#16** — runtime-side `FinalizedTxData` / `IndexerMerkleUpdate` `protocol_version` branding
- **#17** — bridge `activity_notify` migration to `WatchedTransactionHistoryStorage::subscribe`
