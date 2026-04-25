# RFC 0003 — Dapp framework: opinionated SDK, CLI, and templates for Compact contract authors

| Status | Draft |
|---|---|
| Author | (pending) |
| Created | 2026-04-25 |
| Phase | Post-Phase 7, parallel to RFC 0001 |
| Supersedes | — |

## Summary

Stand up a developer-experience layer on top of `moonproof-runtime` that eliminates the provider-wiring, wallet-construction, sync-drain, and dust-fee-balancing boilerplate that every Midnight dapp pays today. Concretely:

- **`moonproof-app-sdk`** — a Rust crate that bundles the six required providers + facade wallet + chain-state sync + fee balancing into a single `MoonproofClient` with sensible defaults for local-dev, testnet, and mainnet.
- **`moonproof` CLI** — `moonproof new <name>`, `moonproof build`, `moonproof deploy`, `moonproof call`, `moonproof test`, `moonproof watch`. Modeled after Anchor / Foundry / Soroban CLI shapes.
- **Starter templates** — counter, escrow, multi-contract dapp scaffolded by `moonproof new`.

The framework is built **on top of `moonproof-runtime`, not into it** — RULES.md §1 forbids silent scaffolding. The runtime crate stays the primitives layer, fully usable by callers who reject the framework's opinions. Everything in this RFC is additive.

## Motivation

### The boilerplate cost is real and measured

For the canonical "deploy a counter, call increment" use case, today's developer pays:

| Path | Total LOC | Real app logic LOC | Wiring LOC |
|---|---|---|---|
| `midnight-js` + TS dapp (`example-counter/counter-cli/src/api.ts`) | 621 | ~32 | ~590 |
| moonproof Rust today (`crates/runtime/examples/mint_deploy.rs`) | 295 | ~30 | ~265 |
| moonproof live-harness test (`tests/contract_deploy_and_call_reaches_in_block.rs`) | 382 | ~30 | ~352 |

The "real app logic" column is the only line a contract author should write. Every line in the wiring column is identical across dapps and reproduces the same six concerns: provider construction, wallet construction, fee balancing config, sync drain, network endpoint plumbing, and ZK artifact paths.

### The runtime is now stable enough to commit to one defaults shape

Phase 7 shipped (`HANDOVER.md` lines 32-46). `contract_deploy_and_call_reaches_in_block` and `mint_then_shielded_transfer_reaches_in_block` both lock the end-to-end contract from concrete provider through finalized on-chain state. The runtime's surface (`crates/runtime/src/lib.rs:90-187`) is the most stable it's ever been. A framework built today won't be invalidated tomorrow.

### Moonproof owns the full stack — the framework collapse is unique to us

`midnight-js` cannot collapse this boilerplate as cleanly because each provider lives in its own package owned by a different team's release cadence: `level-private-state-provider`, `http-client-proof-provider`, `indexer-public-data-provider`, `fetch-zk-config-provider`, the wallet-sdk packages. Bundling them means taking a dependency on every package's API surface forever.

Moonproof owns runtime + prover + wallet facade + indexer client + node client end-to-end. That makes a single bundled-default client honest — there is exactly one source of truth for every wired component, and version skew between layers is impossible by construction.

### Why a structured proposal

The framework introduces opinions: which proof provider to default to, where private state lives, what `moonproof.toml` looks like, what `moonproof new` scaffolds. Each opinion is reversible only by major-version bump. Writing them down once, in one place, lets reviewers attack each opinion individually instead of finding them scattered across PRs.

## Non-goals

- **A new contract language or compiler.** `compactc` stays the source-of-truth for Compact compilation. The framework consumes its outputs (`zkir/<id>.bzkir`, `keys/<id>.{prover,verifier}`, `contract/index.{js,d.ts}`) — it doesn't replace them.
- **Per-contract typed bindings.** Generating ergonomic per-contract Rust / Python / TS wrappers (à la what `compactc` emits for TS) is the job of a sibling RFC, provisionally **RFC 0004 — `moonproof-codegen`**. RFC 0003 is about exposing the **framework**; RFC 0004 will be about exposing **specific compiled contracts** through that framework.
- **A new RPC layer or hosted service.** No `moonproof-cloud`, no managed deployment platform. The CLI runs locally; the SDK runs in the user's process.
- **A wallet UI.** Browser dapp authors use the existing dapp-connector flow; the framework provides the contract surface, not the wallet UX.
- **Mainnet-blessed defaults.** Until moonproof has a mainnet security audit pass (`VISION.md` line 376 — "Mainnet anything" is intentionally out of scope), the framework's mainnet preset is best-effort and emits a warning banner.
- **Hot-reloading or IDE plugins.** `moonproof watch` is a polling re-runner; not a Compact LSP. A future RFC can build that.

## Background — what a dapp builder actually writes today

The numbers above need substance. Here is the existing boilerplate, quoted from current source.

### midnight-js' six required providers

`packages/types/src/providers.ts:32-66` declares the contract:

```ts
export interface MidnightProviders<PCK, PSI, PS> {
  readonly privateStateProvider: PrivateStateProvider<PSI, PS>;
  readonly publicDataProvider: PublicDataProvider;
  readonly zkConfigProvider: ZKConfigProvider<PCK>;
  readonly proofProvider: ProofProvider;
  readonly walletProvider: WalletProvider;
  readonly midnightProvider: MidnightProvider;
  readonly loggerProvider?: LoggerProvider;
}
```

Every dapp must construct all six. None of them have working defaults — each is a constructor invocation with required arguments. The user-side composition pattern is enforced; it is not derivable.

### Provider construction is non-trivial

- `levelPrivateStateProvider(config)` — `level-private-state-provider.ts:701-723` requires both `privateStoragePasswordProvider` and `accountId`, and throws synchronously on missing input. The password-management responsibility lands on the dapp.
- `indexerPublicDataProvider(queryURL, subscriptionURL, ws?)` — `indexer-public-data-provider.ts:757-826` takes two URLs that the dapp's config has to derive from a single network env.
- `httpClientProofProvider(url, zkConfigProvider, config?)` — `http-client-proof-provider.ts:57-73` cross-references the ZK-config provider, so they must be constructed in order.
- `new FetchZkConfigProvider(baseURL)` — `fetch-zk-config-provider.ts:49-63` requires a typed circuit-id parameter. Every Compact contract has its own `K extends string` literal union to thread through.
- `walletProvider` + `midnightProvider` — neither has a constructor. The dapp has to **write its own** by adapting `WalletFacade` (`midnight-wallet/packages/facade/src/index.ts:339-369` requires 7 factory functions in `init`). `example-counter` does this in 75 lines (`api.ts:197-231`), including a workaround comment about a wallet-SDK signing bug.

### Wallet construction is a 90-line ritual

`/tmp/example-counter/counter-cli/src/api.ts:440-506` builds a wallet by:

1. Deriving HD keys for three roles (Zswap, NightExternal, Dust) from a hex seed.
2. Constructing three sub-wallets via three different factory functions.
3. Calling `WalletFacade.init` with a unified config + per-wallet factories.
4. Awaiting `wallet.start(shieldedSecretKeys, dustSecretKey)`.
5. Waiting for a synced state via an Rx observable.
6. Printing addresses.
7. Optionally registering NIGHT UTXOs for dust generation (`api.ts:343-394`, another 50 lines).

This is the same ritual in every example dapp. None of it is the dapp's logic; all of it is wallet boilerplate.

### The Rust path is shorter but still ~265 LOC of wiring

`crates/runtime/examples/mint_deploy.rs` (vendored worked example, intended as a copy-paste template) is 295 LOC. The breakdown:

- ~40 LOC: derive `FundedTestWallet::genesis(...)` and pull keys.
- ~120 LOC: `drain_unshielded` + `drain_dust` helpers (subscribe + collect indexer ticks until end-of-stream).
- ~70 LOC: build the 6-provider bundle (`InMemoryPrivateStateProvider::new`, `IndexerPublicDataProvider::new`, `FileSystemZkConfigProvider::new`, `MoonproofProofProvider::new(EngineProvingProvider::new(prover))`, `FacadeWalletProvider::new`, `NodeClientMidnightProvider::new(PolkadotNodeClient::connect(...))`).
- ~30 LOC: real app logic — build `FeeBalancingConfig`, build `DeployContractOptions`, call `deploy_contract`, print result.

The Rust path is honest about what the system does, but it is still ~10:1 wiring-to-logic. The framework's job is to flip that ratio.

### Ecosystem comparison — what "good" looks like

Other smart-contract platforms have all converged on a similar developer experience:

| Platform | Init | Build | Deploy | Call | Test |
|---|---|---|---|---|---|
| **Anchor (Solana)** | `anchor init my-project` | `anchor build` | `anchor deploy` | (typed client from IDL) | `anchor test` (auto-starts validator) |
| **Foundry (EVM)** | `forge init hello` (scaffolds Counter.sol + test + script) | `forge build` | `forge script script/Counter.s.sol` | `cast call/send` | `forge test` |
| **Hardhat (EVM)** | `npx hardhat init` | `npx hardhat compile` | `npx hardhat ignition deploy` | (typed via typechain) | `npx hardhat test` |
| **Soroban (Stellar)** | `stellar contract init project` | `stellar contract build` | `stellar contract deploy --wasm ... --network testnet --alias name` | `stellar contract invoke --id <id> -- fn --arg val` | `cargo test` |
| **ink! (Polkadot)** | `cargo contract new flipper` | `cargo contract build` | `cargo contract upload + instantiate` | `cargo contract call` | `cargo test` |
| **CosmWasm + ts-codegen** | Rust template + `cargo schema` | `cargo wasm` | `cosmjs deploy script` | (typed client from `ts-codegen`) | `cargo test` |

All of them share five primitives: `init` produces a working scaffold, `build` produces a deployable artifact, `test` runs against a local node (often started by the tool), `deploy` lands the artifact on a configured network, and `call/invoke` exercises the deployed contract. None of them require the developer to hand-wire six providers + a wallet facade.

Moonproof inherits this surface. There is no novelty in the CLI shape — the novelty is being the first to bring it to Midnight.

## Proposed architecture

### Five layers, smallest possible scope per layer

```
                          ┌─────────────────────────────────────┐
                          │ L5  starter templates               │
                          │     counter, escrow, multi-contract │
                          └─────────────────────────────────────┘
                                          ▲ scaffolded by
                          ┌─────────────────────────────────────┐
                          │ L4  moonproof CLI                   │
                          │     new / build / deploy / call /   │
                          │     test / watch / migrate          │
                          └─────────────────────────────────────┘
                                          ▲ orchestrates
                          ┌─────────────────────────────────────┐
                          │ L3  moonproof-app-sdk               │  ← THIS RFC's heart
                          │     MoonproofClient builder         │
                          │     (wires the 6 providers + facade │
                          │      + sync + fee balancing)        │
                          └─────────────────────────────────────┘
                                          ▲ depends on
                          ┌─────────────────────────────────────┐
                          │ L2  moonproof-codegen   (RFC 0004)  │
                          │     compactc artifacts → typed      │
                          │     per-language contract clients   │
                          └─────────────────────────────────────┘
                                          ▲ depends on
                          ┌─────────────────────────────────────┐
                          │ L1  moonproof-runtime   (existing)  │
                          │     primitives — ContractExecutable,│
                          │     deploy_contract, CircuitCallTx, │
                          │     all six provider traits         │
                          └─────────────────────────────────────┘
```

Each layer's scope is minimal:

- **L1 — `moonproof-runtime`** (existing). Stays unchanged. Continues to be usable directly by callers who reject the framework. Nothing in this RFC modifies the runtime crate.
- **L2 — `moonproof-codegen`** (RFC 0004 — to be drafted). Reads `contract-info.json` + ZKIR + ABI and emits typed wrappers. **Out of scope for this RFC**; depends on it conceptually but does not implement it.
- **L3 — `moonproof-app-sdk`** (new crate, this RFC). The bundled defaults + builder. Depends on `moonproof-runtime`, `moonproof-wallet`, `moonproof-prover`, `moonproof-indexer-client`, `moonproof-node-client`.
- **L4 — `moonproof-cli`** (new crate, this RFC). Subcommands shell out to `cargo` for build/test, to `compactc` for compile, and to `moonproof-app-sdk` for deploy/call/watch.
- **L5 — starter templates** (new directory `templates/`, this RFC). Each template is a self-contained workspace `moonproof new` can clone.

### Layer boundaries are load-bearing

The split between L1 and L3 enforces RULES.md §1 (no silent scaffolding) and §6 (Rust core, thin wrappers): every behavior that touches the chain still lives in `moonproof-runtime`, and `moonproof-app-sdk` adds zero new chain-touching logic. The split between L3 and L4 means the SDK is consumable from a non-CLI host (e.g., a long-lived service, a TUI app, a test harness) without dragging in CLI dependencies.

## Component detail

### L3 — `moonproof-app-sdk`

This is the heart of the proposal. The SDK exposes one builder:

```rust
// crates/app-sdk/src/lib.rs (proposed)
use moonproof_app_sdk::{MoonproofClient, NetworkPreset};

let client = MoonproofClient::builder()
    .network(NetworkPreset::LocalDev)        // or ::Testnet, ::Mainnet, ::Custom { ... }
    .wallet_from_seed(seed_hex)              // or .wallet_from_mnemonic, .wallet_from_keystore
    .zk_artifacts_at("./zk")                 // path to the compactc output dir
    .build()
    .await?;
```

The `.build()` call internally:

1. Picks indexer / node / proof-server URLs from the preset (or custom).
2. Constructs `IndexerPublicDataProvider`, `FileSystemZkConfigProvider`, `MoonproofProofProvider`, `NodeClientMidnightProvider`.
3. Derives BIP44 keys for all three roles (NightExternal, Dust, Zswap) from the seed.
4. Spins up the `FacadeState` with three sub-wallets and runs the initial sync drain (`fold_unshielded_ticks` + `fold_dust_events` + `fold_shielded_ticks`).
5. Verifies a non-zero NIGHT balance; if zero on local-dev, bails with a clear "harness isn't seeded" error matching `mint_deploy.rs:106`.
6. Builds a `FeeBalancingConfig` from the synced dust state.
7. Returns a `MoonproofClient` that wraps `Arc<ContractProviders>` plus the synced state and a per-call helper to refresh fee balancing.

#### After: deploy a counter (target shape)

```rust
use moonproof_app_sdk::{MoonproofClient, NetworkPreset};
use moonproof_runtime::CounterExecutable;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let client = MoonproofClient::builder()
        .network(NetworkPreset::LocalDev)
        .wallet_from_seed_env("MIDNIGHT_SEED_HEX")?
        .zk_artifacts_at("./zk/counter")
        .build()
        .await?;

    let counter = client
        .deploy(CounterExecutable::new())
        .await?;

    println!("counter at {}", counter.address());
    let receipt = counter.call("increment", ()).await?;
    println!("incremented in block {}", receipt.block_height);
    Ok(())
}
```

That is the entire program. The 295-line `mint_deploy.rs` collapses to ~15 LOC of real logic. The 590 LOC of TS counter wiring collapses comparably (via the JS surface RFC 0001 ships, see `Cross-RFC interaction` below).

#### Before / after, side-by-side

**Before** — current Rust path (excerpted from `crates/runtime/examples/mint_deploy.rs`):

```rust
let sender = FundedTestWallet::genesis(NetworkId::Undeployed)?;
let params = fetch_chain_parameters(&indexer_http).await?;
let block_ts = Timestamp::from_secs(params.chain_time_secs);
let dust_sk = sender.dust_secret_key();
let zswap_keys = sender.zswap_secret_keys();
let facade = FacadeState::new(
    ShieldedState::init_empty(&zswap_keys, NetworkId::Undeployed),
    UnshieldedState::empty(),
    DustState::init_empty(params.dust, &dust_sk, NetworkId::Undeployed),
    NetworkId::Undeployed,
);
let unshielded_ticks = drain_unshielded(&indexer_http, &sender.bech32_address).await;
let facade = fold_unshielded_ticks(facade, sender.owner_bytes(), unshielded_ticks)?;
let dust_blobs = drain_dust(&indexer_http).await;
let (facade, _) = fold_dust_events(facade, &dust_sk, &dust_blobs, block_ts)?;
// ... 70 more lines for the 6 providers + node-client + proof-engine ...
let providers = Arc::new(ContractProviders::new(/* 6 args */));
let fee_balancing = FeeBalancingConfig::new(facade.dust, dust_sk.clone(), block_ts, ttl);
let mut rng = StdRng::seed_from_u64(rand::thread_rng().r#gen());
let deployed = deploy_contract(
    &mut rng, executable, providers,
    DeployContractOptions::<MintExecutable> {
        constructor_args: (), initial_private_state: (), signing_key: None,
        additional_coin_enc_public_key_mappings: None, current_time: block_ts,
        network_id: "undeployed".to_owned(), persistent_state: None,
        fee_balancing: Some(fee_balancing),
    },
).await?;
```

**After** — same task with `moonproof-app-sdk`:

```rust
let client = MoonproofClient::builder()
    .network(NetworkPreset::LocalDev)
    .wallet_from_genesis_seed()
    .zk_artifacts_at("./zk/mint")
    .build()
    .await?;

let mint = client.deploy(MintExecutable::new()).await?;
```

Diff: ~215 LOC → ~5 LOC for the equivalent operation. The SDK's `wallet_from_genesis_seed()` is a documented test helper alias; production callers use `.wallet_from_seed_env(...)` or `.wallet_from_keystore(...)`.

#### Calling a circuit

**Before** (deduced from `tests/contract_deploy_and_call_reaches_in_block.rs:230-310`):

```rust
let params2 = fetch_chain_parameters(&indexer_http).await?;
let block_ts2 = Timestamp::from_secs(params2.chain_time_secs);
let facade2 = FacadeState::new(/* re-init */);
let unshielded_ticks2 = drain_unshielded(&indexer_http, &sender.bech32_address).await;
let facade2 = fold_unshielded_ticks(facade2, sender.owner_bytes(), unshielded_ticks2)?;
let dust_blobs2 = drain_dust(&indexer_http).await;
let (facade2, _) = fold_dust_events(facade2, &dust_sk, &dust_blobs2, block_ts2)?;
let fee_balancing2 = FeeBalancingConfig::new(facade2.dust, dust_sk, block_ts2, ttl2);
deployed.call_tx.call(&mut rng, &increment_circuit_id(), vec![],
    CallOptions { current_time: block_ts2, network_id: ..., fee_balancing: Some(fee_balancing2), ... }).await?;
```

**After**:

```rust
let receipt = counter.call("increment", ()).await?;
```

The SDK refreshes fee balancing under the hood — the user does not see "between two contract calls, you must re-drain dust events to avoid stale balance state."

#### Querying state

**Before** (excerpted from `example-counter/counter-cli/src/api.ts:80-91`):

```ts
const state = await providers.publicDataProvider
    .queryContractState(contractAddress)
    .then((s) => (s != null ? Counter.ledger(s.data).round : null));
```

**After**:

```rust
let round: Option<u64> = counter.query_state::<u64>("round").await?;
```

Or, with RFC 0004's typed wrappers:

```rust
let round = counter.state().round().await?;
```

### L3 internals — what the SDK does, layer by layer

The builder owns six concerns. Each is implemented as a private module under `crates/app-sdk/src/`:

| Concern | Module | Behavior |
|---|---|---|
| Network presets | `network.rs` | Resolves `LocalDev` to `http://127.0.0.1:8088/api/v4/graphql` + `ws://127.0.0.1:9944` + `http://127.0.0.1:6300`. `Testnet` and `Mainnet` ship hard-coded URLs. `Custom { indexer, node_ws, proof_server }` takes them explicitly. |
| Wallet construction | `wallet.rs` | `from_seed_hex`, `from_mnemonic`, `from_keystore_file`, `from_genesis_seed` (test-only). All paths terminate in a `FacadeState` + cached BIP44 keys. |
| Provider bundle | `providers.rs` | Composes the six providers from L1's concrete impls. Wraps everything in `Arc<ContractProviders>`. |
| Sync drain | `sync.rs` | Wraps `drain_unshielded` + `drain_dust` (currently inlined in `mint_deploy.rs:231-295`) with a single `MoonproofClient::sync()` method. Re-runs lazily before each transaction-emitting call. |
| Fee balancing | `fee.rs` | Builds + refreshes `FeeBalancingConfig` from the latest synced `DustState`. Caches with a TTL aligned to the chain's `dust_grace_period` minus a margin. |
| Receipts + errors | `receipt.rs` | Wraps `FinalizedTxData` in a friendlier `Receipt` that exposes `block_height`, `status`, `tx_hash`, `gas_dust` (mapped from `Fees`). |

Each module is a thin wrapper over existing `moonproof-runtime` / `moonproof-wallet` / `moonproof-indexer-client` types — no new chain logic.

### L4 — `moonproof-cli`

A single binary `moonproof` with subcommands. Each subcommand is a thin shim over `moonproof-app-sdk` (deploy/call/test) or external tools (build).

```
moonproof new <name> [--template counter|escrow|multi]
moonproof build [--release]
moonproof deploy [--network localdev|testnet|mainnet|<custom>] [--keystore <path>]
moonproof call <contract> <circuit> [-- <args>...]
moonproof test [--network localdev]
moonproof watch [<command>]              # re-runs <command> on file changes
moonproof migrate                        # placeholder for ledger version bumps
```

#### Detail per subcommand

- **`moonproof new <name>`** — clones a starter template (default: `counter`) into `<name>/`. Generates a `moonproof.toml`, a `contract/<name>.compact` source file, a `src/main.rs` example calling the SDK, and a `tests/integration.rs` skeleton. Modeled after `forge init` (which scaffolds Counter.sol + test + script).
- **`moonproof build`** — invokes `compactc` on every `.compact` under `contract/`, places outputs in `zk/<contract>/`, then runs `cargo build` for any Rust crates in the workspace. Fails fast on `compactc` errors with the line range. Modeled after `anchor build` and `cargo contract build`.
- **`moonproof deploy`** — reads `moonproof.toml` for default contract + network, builds a `MoonproofClient`, calls `client.deploy(...)`. Writes the resulting address to `.moonproof/<network>/addresses.json` so `moonproof call` can find it by name. Modeled after `stellar contract deploy --alias`.
- **`moonproof call <contract> <circuit> -- args...`** — looks up the contract address from `addresses.json`, builds a `MoonproofClient`, calls the circuit. Args are JSON-decoded to match circuit signature. Modeled after `stellar contract invoke --id <id> -- fn --arg val`.
- **`moonproof test`** — sets the network preset to `LocalDev`, optionally invokes `scripts/start-local-dev.sh`-equivalent (or surfaces "harness not running" if the user prefers manual control), runs `cargo test --all-features`. Modeled after `anchor test` (which auto-starts a validator) and `forge test`.
- **`moonproof watch <cmd>`** — polls the workspace for changes (`.compact`, `.rs`, `moonproof.toml`) and re-runs `<cmd>`. Default `<cmd>` is `moonproof build && moonproof test`. Modeled after `cargo watch`.
- **`moonproof migrate`** — placeholder that reads the workspace's pinned ledger version and surfaces upgrade paths. Implementation deferred to a later RFC; the subcommand exists to reserve the namespace.

#### `moonproof.toml` schema

```toml
[project]
name = "my-dapp"
moonproof_version = "0.1.0"

[contracts.counter]
source = "contract/counter.compact"
zk_dir = "zk/counter"            # output of `moonproof build`
embedded_vk = true               # whether the counter contract embeds its own VK

[networks.localdev]
indexer = "http://127.0.0.1:8088/api/v4/graphql"
node_ws = "ws://127.0.0.1:9944"
proof_server = "http://127.0.0.1:6300"

[networks.testnet]
indexer = "https://indexer.testnet.midnight.network/api/v4/graphql"
# ...

[wallet]
keystore = ".moonproof/keystore.json"
seed_env = "MIDNIGHT_SEED_HEX"   # alternative to keystore
```

The schema is minimal by design — every field has a default for the LocalDev preset.

### L5 — starter templates

Three templates ship initially:

- **`counter`** — single-circuit, no private state. Mirrors the existing `crates/test-fixtures/contracts/counter/counter.compact`. The "hello world" of moonproof.
- **`escrow`** — two-party shielded escrow. Demonstrates private state, shielded coin emission, and witness wiring. The "this is what privacy buys you" demo.
- **`multi-contract`** — two contracts that interact via cross-contract calls. Demonstrates `findDeployedContract` + composing two `DeployedContract`s in a single workflow.

Each template is a complete workspace with `moonproof.toml`, contract source, build script, integration test, README. `moonproof new` clones one of these and rewrites identifiers.

## Opinionated defaults

The framework's value comes from picking defaults that are correct 90% of the time. Each is documented and overridable.

| Concern | Default | Rationale |
|---|---|---|
| Local-dev network | indexer `http://127.0.0.1:8088/api/v4/graphql`, node `ws://127.0.0.1:9944`, proof-server `http://127.0.0.1:6300` | Matches `harness/standalone.yml` exactly (`VISION.md` lines 67-69). Anyone running `scripts/start-local-dev.sh` gets a working SDK out of the box. |
| Private-state storage | In-memory by default, file-backed via `--persist <path>` | LevelDB password management is a real burden (`level-private-state-provider.ts:701-723`). Defer it to opt-in. The on-disk format is documented so users can swap to LevelDB without breaking layout. |
| Proof provider | In-process `MoonproofProofProvider` (native Rust prover) on local-dev and testnet; `httpClientProofProvider` on mainnet | Native Rust prover beats the HTTP roundtrip (`VISION.md` lines 12-13). On mainnet, falls back to HTTP for users who don't have SRS files locally. |
| ZK artifacts | `FileSystemZkConfigProvider::new("./zk/<contract>")` | Mirrors `compactc`'s output layout. `moonproof build` writes there; `moonproof deploy` reads from there. One canonical location. |
| Wallet keystore | `.moonproof/keystore.json` (encrypted) or `MIDNIGHT_SEED_HEX` env var | Keystore for production, env for CI. Both are explicit; no implicit "uses ~/.midnight by default" magic. |
| Network ID | `undeployed` for localdev, `testnet` / `mainnet` for those presets | Matches the harness's `setNetworkId('undeployed')` requirement (auto-memory line 19). |
| TTL | 1 hour from chain-time-now | Matches `crates/runtime/src/utils/ledger_utils::ttl_one_hour`. |
| Fee balancing | Always on for non-ClaimRewards txs; surfaces a clear "no dust available" error with remediation steps if the wallet is unfunded | Matches the dust-required invariant (`VISION.md` lines 228-232) — there is no good reason to make the user opt in to fee balancing. |
| Sync model | Pull-on-demand: each transaction re-syncs unshielded + dust before fee balancing | Cheaper than running a long-lived sync task for one-off CLI deploys. The long-lived `Watcher` from `crates/runtime/src/sync.rs` is available for apps that need it via `client.watch(...)`. |

The defaults pick a side on every dimension. The point of the framework is that the picks are correct often enough that overriding them is rare — and when overriding is needed, every option is reachable through the builder.

## Cross-RFC interaction with RFC 0001 (multi-language FFI)

RFC 0001 ships moonproof's Rust crates as idiomatic libraries in Python, Kotlin, Swift, Go, .NET, and Node. RFC 0003 lives upstream of that exposure: when 0001 generates bindings, the `moonproof-app-sdk` crate is one of the Rust crates getting bound, and the resulting host-language SDKs include the `MoonproofClient` builder.

The dependency direction is one-way:

```
RFC 0003 (this RFC, builds on L1)        — defines MoonproofClient
        │
        │ exposed by RFC 0001's UniFFI / NAPI bindings
        ▼
RFC 0001 (FFI surface, builds on L1)     — generates per-language bindings
        │
        │ host code calls MoonproofClient via UniFFI / NAPI
        ▼
Host language dapp (Python / Kotlin / Swift / Go / .NET / TS)
```

What this RFC commits to:

- The `MoonproofClient` API is designed to be UniFFI-friendly: every public method is `async fn`, returns concrete types (not generics), and uses owned types or `Arc<T>` rather than borrows that don't cross FFI.
- The `NetworkPreset` enum is `Send + Sync + 'static` so it crosses every FFI boundary cleanly.
- Errors derive `thiserror::Error` and the FFI bindings re-expose them as host-native exception types via UniFFI's error model.

What this RFC does **not** commit to:

- A specific shipping order vs RFC 0001. They are independent. The Rust SDK can ship before any binding lands; bindings can ship one host at a time.
- The exact FFI binding shape. RFC 0001 owns binding decisions (Python's `MoonproofClient` may use kwargs while Kotlin's takes a builder; that's RFC 0001's call).

If RFC 0001 ships first with a binding for `moonproof-runtime` directly, host-language users live with the boilerplate that RFC 0003 fixes. If RFC 0003 ships first as a Rust crate, the Rust users get the win first and host languages catch up when 0001 binds the SDK. Both orders are workable.

## Testing strategy

Per RULES.md §5 (unit AND integration required) and §4 (port all tests).

### Unit tests

- **`moonproof-app-sdk`** — every builder method, every preset, every wallet-derivation path. `MoonproofClient::builder().network(...).build()` against a mock provider bundle. `~80` unit tests target.
- **CLI subcommand parsing** — `clap`-based test suite using `clap`'s `Command::try_get_matches_from`. No I/O.

### Integration tests

- **Live-harness end-to-end** — gated by `#[ignore]` + `require_local_dev` (matching the existing pattern at `crates/wallet/tests/genesis_submission_integration.rs`). One test per starter template:
  - `counter_template_deploys_and_increments` — `moonproof new`, `moonproof build`, `moonproof deploy`, `moonproof call increment`. Asserts the counter's on-chain `round` advances.
  - `escrow_template_full_lifecycle` — deposit + release + cancel. Asserts shielded coin commitments land and decrypt for the recipient.
  - `multi_contract_template_cross_calls` — deploy two contracts, exercise a cross-contract call.
- **CLI smoke tests** — `moonproof new` + `moonproof build` (no deploy). Asserts the scaffolded project compiles `compactc` and `cargo` clean.

### Cross-binding contract suite (when RFC 0001 ships)

The same scenarios in `tests/contract/` (RFC 0001's cross-binding test pattern) execute through `moonproof-app-sdk` from each language. Drift between the Rust `MoonproofClient::deploy` and the Python `Client.deploy` is caught here.

### Compatibility tests

Per RULES.md §11 (load-bearing tests must not be removed without justification), every starter template gets a dedicated test that survives ledger version bumps. When `midnight-ledger` bumps the on-chain protocol, the framework's templates either adapt or surface a migration error — they do not silently break.

## Migration

There is nothing to migrate. The framework is additive:

- `moonproof-runtime` callers using the current builder pattern (`crates/runtime/examples/mint_deploy.rs`-style) keep working unchanged.
- `moonproof-wallet` direct callers (e.g., the existing wallet crate's integration tests) keep working unchanged.
- The framework opt-in is `[dependencies] moonproof-app-sdk = "0.1"` in a downstream `Cargo.toml`.

Existing example dapps in the moonproof tree (`crates/runtime/examples/mint_deploy.rs`) are kept as the documented "what the SDK does for you" reference — they become educational, not the recommended path.

## Phased rollout

| Phase | Scope | Gate |
|---|---|---|
| **A** | `moonproof-app-sdk` Rust crate — builder + presets + sync + fee balancing | Everything below depends on it landing first |
| **B** | First starter template (`counter`) + `moonproof new counter <name>` | A complete |
| **C** | `moonproof build`, `moonproof test`, `moonproof watch` CLI subcommands | B complete; uses scripts/local-dev for harness |
| **D** | `moonproof deploy`, `moonproof call`, `addresses.json` plumbing | C complete |
| **E** | `escrow` and `multi-contract` templates | D complete; flushes out non-counter use cases |
| **F** | `moonproof migrate` placeholder + ledger version bump tooling | E complete |

A→D is the MVP. E adds confidence that the framework holds for non-trivial contracts. F is opportunistic — only relevant when the chain bumps a ledger version.

## Risks and honest tradeoffs

### Frameworks hide knobs that some apps need

The whole point of the framework is to hide six providers behind a builder. Some apps will outgrow that:

- A custom KMS-backed signing flow that needs to inject a non-default `WalletProvider`.
- A multi-tenant service where each request uses a different wallet (the SDK's "one client = one wallet" model is wrong for that shape).
- A service that wants to share a single sync loop across many calls (the SDK's pull-on-demand model is wasteful here).

**Mitigation: explicit escape hatches.** Every level of the SDK exposes the underlying primitives. `MoonproofClient::providers() -> Arc<ContractProviders>` returns the L1 bundle, and `MoonproofClient::wallet_state() -> &FacadeState` returns the live wallet state. Callers who outgrow the SDK can grab the raw primitives without rewriting from scratch. The escape hatch is documented in `crates/app-sdk/src/lib.rs`'s module doc comment, not buried in a lower-level type.

### Defaults can become wrong with no clear migration

If midnight-local-dev changes its default port, the SDK's `LocalDev` preset goes stale. If the chain bumps `dust_grace_period`, the SDK's fee-balancing TTL drifts.

**Mitigation: lockstep refresh discipline.** The same script that refreshes `harness/standalone.yml` (`scripts/sync-local-dev.sh`) also refreshes `crates/app-sdk/src/network.rs`'s `LocalDev` preset constants. Per RULES.md §9 (pin upstream versions, update deliberately), the bump is a single explicit commit. The same applies to `dust_grace_period` — a bump is its own commit with the SDK's TTL adjusted.

### "Single bundled client" makes per-request flows harder

The SDK's natural model is "construct one `MoonproofClient`, use it for the lifetime of the program." That fits CLIs and single-tenant apps. It fights multi-tenant request handlers.

**Mitigation: the builder is cheap to call.** `MoonproofClient::builder().build()` does sync + provider bundle assembly — both well under 1 second on a hot harness. Per-request construction is acceptable. For services that genuinely need a long-lived shared sync state, the L1 `Watcher` is documented as the right tool, not the L3 client.

### The CLI duplicates `cargo` and `compactc`

Every CLI surface that wraps an existing tool risks divergence — `moonproof build` could accept different flags than `cargo build` or `compactc`.

**Mitigation: pass-through, don't reinvent.** `moonproof build` invokes `compactc` and `cargo` as subprocesses with their own flags forwarded. The CLI adds project-aware default paths (it knows where `moonproof.toml` lives) but does not re-implement either tool's option surface. `moonproof build -- --release` forwards `--release` to `cargo build`.

### Templates rot

Starter templates that ship today will be stale in six months — Compact will gain features, the ledger will bump, the wallet API will evolve.

**Mitigation: each template is a tested integration test.** `cargo test -- --ignored counter_template_deploys_and_increments` runs the full pipeline end-to-end against a live harness. If a template breaks, a CI run flags it before users find it. Templates are not write-and-forget; they are first-class tests.

### Maintainer concentration

A framework adds surface that needs ongoing care. If only one person maintains it, drift is guaranteed.

**Mitigation: scope discipline.** The framework intentionally implements zero new chain logic. Every behavior is a wrapper over an existing crate. When the underlying crate ships a fix, the framework inherits it for free. The framework's maintenance is "rebuild bindings and templates against the latest crates," not "track six independent ecosystems."

## Open questions

1. **Do we ship `moonproof.toml` or piggyback on `Cargo.toml`?** Foundry uses `foundry.toml`, Soroban embeds in `Cargo.toml`, Anchor uses `Anchor.toml`. The current draft picks `moonproof.toml` for clear separation, but a `[package.metadata.moonproof]` section in `Cargo.toml` would avoid a second config file. Decision deferred to implementation.
2. **Does `moonproof new` clone from a git repo or vendor templates in the CLI binary?** Embedded templates (in the binary) are reproducible offline; git-cloned templates are easier to update. Anchor vendors; Foundry uses a remote `forge install` model. Lean toward vendoring for the v1 ship — keeps the CLI hermetic.
3. **How does the SDK handle network-id collisions across a single process?** Today `setNetworkId` is a process-global on the JS side and a per-call argument on the Rust side. The SDK's `MoonproofClient` carries network-id as state, but two clients targeting different networks in the same process need to be safe. Probably fine in Rust (no global state), but worth a unit test.
4. **Should the SDK ship a "deploy from compactc output without writing a `ContractExecutable`" path?** Today every contract needs a Rust `impl ContractExecutable` (e.g. `CounterExecutable`, `MintExecutable`). RFC 0004 (codegen) will fix this for typed callers. As an interim, should the SDK accept raw VM op sequences + ZK config and let the user deploy without writing Rust glue? Maybe, but the right place for that is RFC 0004, not 0003.
5. **What's the keystore format?** A custom moonproof format, or BIP39 + standard keystore JSON? Likely BIP39 + a standard JSON shape — interop with existing wallet UIs matters more than custom branding.
6. **Does the framework take a stance on `compactc` version pinning?** Today the user manages `~/.compact/versions/...` themselves (`HANDOVER.md` line 47). Framework-pinning would be ergonomic but adds another moving part. Lean toward "user manages compactc; we document the supported range."
7. **Should `moonproof watch` invoke the proof server in-process or assume it's already running?** In-process is more ergonomic but adds a dependency on `moonproof-prover`'s embedded mode. Existing moonproof users already start the proof server externally via the harness — match that pattern.

## What this proposal explicitly does NOT promise

- **Production-ready on day one.** The phased rollout (A → F) means each layer ships with its own test gate. Phase A → D is the MVP; nothing later than D is committed to a date.
- **Mainnet-grade defaults.** Until moonproof has a security audit pass, the `Mainnet` preset emits a banner: "moonproof's mainnet preset has not been audited for production use; proceed at your own risk." That banner stays until the audit lands.
- **A perfect 1:1 mapping with `midnight-js`.** Some midnight-js patterns (RxJS observables, scoped transactions with `withContractScopedTransaction`) translate directly into the Rust idiom; others don't. The SDK's surface is "as much of `midnight-js`'s value as Rust can express idiomatically," not "every TS function gets a Rust shim."
- **Backwards compatibility before 1.0.** The SDK is `0.x` until enough downstream apps have shipped against it that breaking the surface is genuinely costly. Until then, breaking changes are expected and the migration story is "read the changelog, fix the call sites."
- **Zero learning curve.** The framework removes ceremony, not learning. A new user still has to understand `compactc`, ZK proving, dust fees, and the privacy model. The framework just stops them from re-implementing wallet wiring before they get to those concepts.

## Decision log

| Date | Decision | Rationale |
|---|---|---|
| 2026-04-25 | RFC drafted as 0003 (post-Phase 7 stability check) | The runtime is genuinely stable now (`HANDOVER.md` lines 32-46 — `contract_deploy_and_call_reaches_in_block` and `mint_then_shielded_transfer_reaches_in_block` both green). Drafting earlier would have meant designing against a moving target. |
| 2026-04-25 | Five-layer split (runtime / codegen / app-sdk / cli / templates) | Keeps L1 unchanged (no silent scaffolding per RULES.md §1), separates RFC 0004's codegen concern, lets L3 ship independently of L4. |
| 2026-04-25 | `moonproof-app-sdk` as a new crate, not a feature flag on `moonproof-runtime` | A feature flag would mean every runtime user pulls the SDK's deps (Tokio runtime, sync drain helpers, etc.). New crate keeps the runtime crate's dep footprint minimal. |
| 2026-04-25 | CLI shape modeled after Anchor + Foundry + Soroban hybrid | `init` / `build` / `deploy` / `call` / `test` is the universal vocabulary; matching it lowers cross-ecosystem learning cost. The novelty here is bringing it to Midnight, not inventing new verbs. |
| 2026-04-25 | Local-dev defaults baked into the SDK as constants synced from `harness/standalone.yml` | Anyone running `scripts/start-local-dev.sh` gets a working SDK with zero config. Mismatches caught at refresh-time per RULES.md §9. |
| 2026-04-25 | Native Rust prover as the default proof provider on local-dev and testnet | Performance (`VISION.md` lines 12-13) is the whole reason moonproof exists; the framework should expose that win as the default. HTTP fallback for users without SRS files. |
| 2026-04-25 | Defer typed-per-contract bindings to RFC 0004 | Mixing "framework" and "codegen" concerns in one RFC would balloon the scope and conflate two reviewable decisions. Each RFC is small enough to review in one pass. |

## Cross-references

- [`docs/RULES.md`](../RULES.md) — §1 (no silent scaffolding), §3 (read source first), §6 (Rust core, thin wrappers), §9 (pin upstream versions), §11 (load-bearing tests), §14 (no project tracking in code). All bind this RFC.
- [`docs/VISION.md`](../VISION.md) — phase plan; this RFC slots in post-Phase 7 alongside RFC 0001. The "what moonproof is becoming" section names the JS-replacement story this RFC is the developer-facing layer of.
- [`docs/HANDOVER.md`](../HANDOVER.md) — current state baseline. Phase 7 is shipped; this RFC depends on that.
- [`docs/rfcs/0001-multi-language-ffi-bridges.md`](0001-multi-language-ffi-bridges.md) — sibling RFC. The relationship is documented above ("Cross-RFC interaction"). Independent ship orders.
- [`crates/runtime/src/lib.rs`](../../crates/runtime/src/lib.rs) — L1, the existing primitives the SDK builds on.
- [`crates/runtime/examples/mint_deploy.rs`](../../crates/runtime/examples/mint_deploy.rs) — current 295-line worked example. The framework's job is to make this 15 lines.
- [`crates/runtime/tests/contract_deploy_and_call_reaches_in_block.rs`](../../crates/runtime/tests/contract_deploy_and_call_reaches_in_block.rs) — current 382-line live-harness test. After the framework, the same test reduces to ~30 lines + assertions.
- [`crates/wallet/src/facade/mod.rs`](../../crates/wallet/src/facade/mod.rs) — L1's wallet primitives. Unchanged by this RFC.
- [`packages/types/src/providers.ts`](https://github.com/midnightntwrk/midnight-js/blob/main/packages/types/src/providers.ts) — the six-provider contract this RFC bundles away.
- [Anchor docs](https://www.anchor-lang.com/docs/installation) — CLI prior art for `init`/`build`/`deploy`/`test`.
- [Foundry book](https://getfoundry.sh/getting-started/first-steps) — CLI prior art for `init`/`build`/`script`/`test`.
- [Soroban CLI](https://developers.stellar.org/docs/build/smart-contracts/getting-started/hello-world) — prior art for `contract init`/`build`/`deploy --alias`/`invoke --id`.
- [ink! getting-started](https://use.ink/docs/v6/getting-started/creating-an-ink-project) — prior art for `cargo contract new` + `cargo contract build/upload/instantiate/call`.
- [CosmWasm ts-codegen](https://github.com/CosmWasm/ts-codegen) — prior art for the Rust → typed-host-language client codegen pattern that RFC 0004 will adopt.

## Provisional next RFC

**RFC 0004 — `moonproof-codegen`**: per-contract typed bindings. Reads `compactc` output (`contract-info.json` + ABI + ZKIR) and emits Rust + TS + Python + Kotlin + Swift + Go + .NET clients with typed `deploy(args)` and `call.<circuit>(args)` methods. Builds on RFC 0001 (the FFI surface) and RFC 0003 (the framework that hosts the generated client). Sequential dependency: 0001 + 0003 land first, then 0004 stitches them together.
