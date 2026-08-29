# Upstream → moonproof crate map

Single reference for which moonproof crate ports which upstream
package. Use this to track what's covered and where new upstream
features should land.

Three upstream sources tracked:

- **`midnight-ledger`** — Rust ledger primitives (transactions,
  storage, ZKIR, zswap, dust, onchain runtime).
- **`midnight-wallet`** — TypeScript SDK
  (`@midnight-ntwrk/wallet-sdk-*`).
- **`midnight-js`** — TypeScript dApp framework
  (`@midnight-ntwrk/midnight-js-*`).

## Version pins

moonproof tracks the **ledger 8** line, the same one mainnet and
`midnight-node` 1.0.x run. The ledger 9 line (node 2.x, proof-server
9.0.0-rc, indexer 4.4, midnight-js 5.0-beta, compactc 0.33) is still
release-candidate.

| What | Pinned here | Where | Upstream ledger-9 line |
|---|---|---|---|
| ledger crates | `branch = "ledger-8"` (8.2.0-rc.1) | `Cargo.toml` | `crate-ledger-9.1.0.0-rc.4` |
| `@midnight-ntwrk/ledger-v8` | 8.1.1 | `packages/sdk/package.json` | `@midnightntwrk/ledger-v9` 1.0.0-rc.4 |
| midnight-node image | 1.0.1 (ledger 8) / 2.1.0-beta.1 (ledger 9) | `crates/harness/src/spec.rs`, `harness/standalone.yml` | same |
| indexer-standalone image | 4.3.5 | same | 4.4.0-rc.2 |
| proof-server image | 8.1.0 | same | 9.0.0-rc.7 |
| indexer GraphQL schema | v4.3.5 | `scripts/sync-indexer-schema.sh` → `crates/indexer-client/graphql/schema.graphql` | v4.4.0-rc.2 |
| compactc fork | 0.34.100-runtime-ir.1 | `crates/cli/src/toolchain/install.rs` | same (rebased onto upstream `main`) |

The indexer image tag, the schema sync ref, and the vendored
`harness/standalone.yml` must move together — a schema newer than the
running server makes every query referencing a new field fail.

Note the ledger-8 branch is not linear: tag `ledger-8.1.1` predates the
ZKIR 2.1 `IrSource::load_from_tagged` API the prover uses, so the pin
tracks the branch rather than that tag.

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
