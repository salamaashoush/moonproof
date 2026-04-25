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

The framework exposes two parallel deployment paths against the same `MoonproofClient`:

- **Typed**: `client.deploy(executable)` takes a `ContractExecutable` impl (today: hand-written; via RFC 0004's codegen: generated). Compile-time arg/result types; what user-written dapps will mostly use.
- **Dynamic**: `client.deploy_from_ir(runtime_ir_path, witnesses)` takes a path to `runtime-ir.json` (the language-agnostic IR emitted by the patched compactc — see RFC 0004 for the schema and emitter) plus a witnesses callback. Runtime-loaded; what `moonproof call` and tooling use to deploy any contract without per-contract Rust code.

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
    .wallet_from_keystore("alice")           // RECOMMENDED — uses RFC 0002 keystore
    .zk_artifacts_at("./zk")                 // path to the compactc output dir
    .build()
    .await?;
```

#### Generic over providers — `MoonproofClient<P = DefaultProviders>`

The client is generic in its provider stack. Rust users get monomorphized static dispatch on the happy path; FFI exposure stays opaque-handle-friendly via a dyn-erased default. This is the `sqlx::Pool<DB>` pattern adapted for our six-provider bundle:

```rust
pub struct MoonproofClient<P = DefaultProviders> {
    providers: Arc<P>,
    state: Arc<RwLock<ClientState>>,         // internal mutable state, never escapes
}
pub type DefaultClient = MoonproofClient<DefaultProviders>;

impl MoonproofClient {                       // inherent impl on the default-typed alias
    pub fn builder() -> Builder<DefaultProviders> { ... }
}
impl<P: ProviderBundle> MoonproofClient<P> {
    pub async fn deploy_intent<E>(&self, exec: E) -> Result<DeployIntent<E>> { ... }
    pub async fn snapshot(&self) -> Result<WalletSnapshot> { ... }
}
```

This addresses the Rust-engineer review concern that `Arc<dyn ContractProviders>` baked into the type forces every call site to pay dynamic dispatch even when the provider set is statically known. Generic users keep the optimizer happy; FFI users (RFC 0001) consume the `DefaultClient` alias which is the dyn-erased shape UniFFI/NAPI bind.

The `.build()` call internally:

1. **Verifies the chain by querying the live node's chain-id**, not by reading the preset name. Asserts the response matches the expected chain-id constant for the named preset. A `LocalDev` preset connecting to a node that returns mainnet's chain-id refuses to build with a clear diagnostic. This is the same `assert_chain_matches(&node_ws, expected)` helper RFC 0002's faucet uses.
2. Picks indexer / node / proof-server URLs from the preset (or custom).
3. Constructs `IndexerPublicDataProvider`, `FileSystemZkConfigProvider`, `MoonproofProofProvider`, `NodeClientMidnightProvider`.
4. Derives BIP44 keys for all three roles (NightExternal, Dust, Zswap) from the keystore-decrypted `Secret<Seed>` (RFC 0002).
5. Spins up the `FacadeState` with three sub-wallets and runs the initial sync drain (`fold_unshielded_ticks` + `fold_dust_events` + `fold_shielded_ticks`).
6. Verifies a non-zero NIGHT balance; if zero on local-dev, bails with a clear "harness isn't seeded" error matching `mint_deploy.rs:106`.
7. **Does NOT cache `FeeBalancingConfig` in the client.** Fee balancing is computed fresh per transaction from the chain's authoritative `generationless_fee_availability` (see "DUST handling" below).
8. Returns a `MoonproofClient<DefaultProviders>` that wraps `Arc<ContractProviders>` plus the synced state guarded by interior `RwLock`.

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

#### Two-phase deploy and call: `deploy_intent()` + `submit()`

Collapsing build + prove + submit into a single `client.deploy(...)` await is friendly for examples and hostile for testing, observability, and tx composition. The SDK exposes both forms:

```rust
// One-shot convenience (the "After" sample above):
let counter = client.deploy(CounterExecutable::new()).await?;

// Two-phase explicit form — the canonical lower-level API:
let intent = client.deploy_intent(CounterExecutable::new()).await?;
//   intent: DeployIntent<CounterExecutable>
//   - intent.preimage_tx() -> &UnprovenTransaction       // inspect before proving
//   - intent.estimated_fee() -> DustAmount               // from this RFC's fee model
//   - intent.merge_with(other_intent) -> ComposedIntent  // for multi-contract atomic deploys
let counter = intent.submit().await?;

// Same pattern for circuit calls:
let intent = counter.call_intent("increment", ()).await?;
let receipt = intent.submit().await?;
```

The convenience `deploy()` is `deploy_intent().await?.submit().await`. Hosts that need to inspect, compose, or cancel between proving and submission have a natural seam; hosts that don't pay nothing extra. The two-phase form also gives RFC 0001's FFI bindings a natural cancellation point — host code can drop the intent without submitting.

#### Dynamic deployment from `runtime-ir.json`: `deploy_from_ir()`

Parallel to the typed `deploy(executable)` path, the SDK exposes a runtime-loaded path that takes a `runtime-ir.json` file (the language-agnostic IR emitted by the patched compactc — see RFC 0004 for the schema):

```rust
let counter = client
    .deploy_from_ir(
        "./zk/counter/compiler/runtime-ir.json",
        Arc::new(NoWitnesses),                // counter has no witnesses
    )
    .await?;

// Calls go through the same DeployedContract surface, just with
// dynamic JSON-shaped args (matched against runtime-ir.json's
// circuits[].arguments + descriptors at call time):
let receipt = counter.call("increment", serde_json::json!([])).await?;
```

The witnesses callback is the same shape as RFC 0001's `SigningProvider`: a trait object the host implements (`Arc<dyn Witnesses>`), `Send + Sync`, taking witness name + JSON-shaped context and returning JSON-shaped return values. Decoded against `runtime-ir.json::witnesses[]` schemas at runtime; type errors surface at the boundary, not inside the circuit.

`deploy_from_ir` is what makes `moonproof call <contract> <circuit> -- <args>` a real CLI subcommand without per-contract Rust code, what makes RFC 0001's UniFFI surface useful before RFC 0004's typed clients ship, and what lets dapp tooling (debuggers, inspectors, orchestrators) deploy any contract by reading its IR. The typed path is sugar over the dynamic path: a generated `CounterClient` from RFC 0004 is just `deploy_from_ir(...)` plus per-circuit typed wrappers.

Internally, `deploy_from_ir` parses the JSON via `moonproof_runtime_ir::from_path` and constructs a `runtime_ir_driver::IrExecutable` — a `ContractExecutable` impl that walks the IR's `Statement` / `Expression` body, executes pre-expanded `vm-ops` against `midnight_onchain_runtime::QueryContext`, and dispatches witness calls to the host callback. From the runtime's perspective, it's just another `ContractExecutable`.

#### `client.snapshot()` — owned wallet view, never `&FacadeState`

The original draft promised `MoonproofClient::wallet_state() -> &FacadeState` as an escape hatch. Two reviewers flagged this independently: a Rust-borrow on per-call mutable state forces the client into `Arc<RwLock<...>>` plumbing where every snapshot read contends with every fee-balancing refresh, and an unrestricted `&FacadeState` leaks unredacted secret material across the FFI boundary in violation of RFC 0001's secret-handling rules.

The replacement is a snapshot type:

```rust
impl<P: ProviderBundle> MoonproofClient<P> {
    /// Returns an owned, FFI-safe, redacted snapshot of the wallet at the
    /// last sync point. Cheap to clone, `Send + 'static`. Crosses RFC 0001's
    /// FFI boundary as a value type (no Secret<T> fields).
    pub async fn snapshot(&self) -> Result<WalletSnapshot> { ... }
}

#[derive(Clone)]                              // intentional — no Secret fields
pub struct WalletSnapshot {
    pub addresses: WalletAddresses,           // bech32 strings only
    pub balances: WalletBalances,             // NIGHT, DUST, shielded — all u128
    pub dust_state: DustView,                 // available, pending, ready_at
    pub last_synced: BlockHeight,
}
```

`WalletSnapshot` carries everything a UI or status display needs without exposing secret material. Host languages can `print(snapshot)` safely. The full `FacadeState` is still reachable for users who explicitly opt out of the SDK — RFC 0003's `client.providers() -> Arc<ContractProviders>` returns the L1 bundle and they can build a `FacadeState` themselves — but it is not a routine accessor.

#### DUST handling — chain authoritative, never TTL-cached

The original draft proposed caching a `FeeBalancingConfig` in the client with a TTL "aligned to `dust_grace_period` minus a margin." A blockchain-protocol reviewer flagged this as exactly the wrong direction: the wallet-side `available_dust` projection is known to drift from the chain's view (`VISION.md:260`), and the chain's `generationless_fee_availability` is the only authoritative source. TTL-caching makes drift maximally likely.

The corrected model:

- **Every transaction-emitting call re-queries the chain's authoritative dust state** before fee-balancing. The query cost (one indexer round-trip per tx) is negligible compared to proving cost (seconds to minutes).
- **The client surfaces a typed `DustNotYetGenerated { ready_at: Timestamp }` error** when a freshly-funded wallet's NIGHT UTXOs have been registered for dust generation but the 3-hour grace period hasn't elapsed. The error includes the exact `ready_at` timestamp from chain so callers can `tokio::time::sleep_until(ready_at)` or surface a "wait N minutes" UX.
- **No `FeeBalancingConfig` in the client struct.** It's a per-call value built from the just-queried chain state.

This trades a small amount of latency per call for correctness against a well-documented foot-gun.

#### `wallet_from_genesis_seed()` is `LocalDev`-only

The genesis seed `0x00..01` (`crates/wallet/src/testing.rs:86-88`) is a local-dev convenience. On testnet/mainnet it derives a wallet that is either useless (no pre-funding) or actively a footgun (a tutorial that pastes the genesis seed into a mainnet config). The builder enforces this:

```rust
let client = MoonproofClient::builder()
    .network(NetworkPreset::Testnet)         // <- not LocalDev
    .wallet_from_genesis_seed()              // <- compile-time refuses or runtime errors
    .build()
    .await?;
// Error: wallet_from_genesis_seed() is only valid for NetworkPreset::LocalDev.
//        Use .wallet_from_keystore(...) for testnet/mainnet.
```

The genesis-seed alias also requires a feature flag (`#[cfg(feature = "test-helpers")]`) so it's compile-time excluded from production builds entirely.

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
| Network presets | `network.rs` | Resolves `LocalDev` to `http://127.0.0.1:8088/api/v4/graphql` + `ws://127.0.0.1:9944` + `http://127.0.0.1:6300`. `Testnet`/`Mainnet` ship hard-coded URLs. **All presets verify the live node's chain-id matches the expected constant before `.build()` returns.** `Custom { indexer, node_ws, proof_server, expected_chain_id }` takes the chain-id explicitly so custom networks aren't a chain-id verification escape hatch. |
| Wallet construction | `wallet.rs` | `from_keystore` (recommended), `from_mnemonic` (interactive), `from_seed_env` (CI, requires `MOONPROOF_INSECURE_SEED_FROM_ENV=yes-i-know`), `from_genesis_seed` (gated behind `feature = "test-helpers"`, refuses non-`LocalDev`). All paths terminate in a `FacadeState` + cached BIP44 keys held as `Secret<T>` (RFC 0002). |
| Provider bundle | `providers.rs` | Composes the six providers from L1's concrete impls. Wraps everything in `Arc<P>` where `P: ProviderBundle`; `DefaultProviders` is the named alias for the standard production stack. |
| Sync drain | `sync.rs` | Wraps `drain_unshielded` + `drain_dust` (currently inlined in `mint_deploy.rs:231-295`) with a single `MoonproofClient::sync()` method. Re-runs before each transaction-emitting call. |
| Fee state | `fee.rs` | **No caching.** Per-tx, queries the chain's `generationless_fee_availability` and constructs a fresh `FeeBalancingConfig`. Surfaces `DustNotYetGenerated { ready_at }` as a typed error when registration grace period has not elapsed. |
| Receipts + errors | `receipt.rs` | Wraps `FinalizedTxData` in a friendlier `Receipt` that exposes `block_height`, `status`, `tx_hash`, `gas_dust` (mapped from `Fees`). |
| IR-driven deploy | `ir_deploy.rs` | `client.deploy_from_ir(path, witnesses)`. Loads runtime-ir.json via `moonproof_runtime_ir::from_path` (already-shipped crate), constructs an `IrExecutable` (Task #6 — interpreter for `Statement`/`Expression` body IR + vm-ops execution against `midnight_onchain_runtime::QueryContext`), threads through the same `deploy_intent`/`submit` machinery as the typed path. Returns `DeployedContract` with the same surface as `client.deploy(...)`. The `Witnesses` trait is the host-side callback — same shape as RFC 0001's `SigningProvider`, decodes JSON-shaped args/results against `runtime-ir.json::witnesses[]`. |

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
- **`moonproof call <contract> <circuit> -- args...`** — looks up the contract address from `addresses.json`, builds a `MoonproofClient`, deploys via `deploy_from_ir(<contract>'s runtime-ir.json, witnesses)`, calls the circuit. Args are JSON-decoded against `runtime-ir.json::circuits[].arguments[]` types resolved through `descriptors[<id>]`. The witnesses callback is configured via `[contracts.<name>.witnesses]` in project config, defaulting to a no-witness implementation when the contract has none. Modeled after `stellar contract invoke --id <id> -- fn --arg val`.
- **`moonproof test`** — sets the network preset to `LocalDev`, optionally invokes `scripts/start-local-dev.sh`-equivalent (or surfaces "harness not running" if the user prefers manual control), runs `cargo test --all-features`. Modeled after `anchor test` (which auto-starts a validator) and `forge test`.
- **`moonproof watch <cmd>`** — polls the workspace for changes (`.compact`, `.rs`, `moonproof.toml`) and re-runs `<cmd>`. Default `<cmd>` is `moonproof build && moonproof test`. Modeled after `cargo watch`.
- **`moonproof migrate`** — placeholder that reads the workspace's pinned ledger version and surfaces upgrade paths. Implementation deferred to a later RFC; the subcommand exists to reserve the namespace.

#### Project config — `Cargo.toml` first, `moonproof.toml` for non-Rust hosts

For Rust projects, the SDK reads `[package.metadata.moonproof]` from `Cargo.toml`. Two TOML files of build config is the configuration sprawl Foundry/Anchor ecosystems are already pushing back on (the DX reviewer flagged this directly: "make Rust authors maintain two TOML files of build config" is exactly the wrong default). Soroban does it the right way — embed in `Cargo.toml` — and we follow that pattern.

A non-Rust host (TS, Python, Kotlin) doesn't have `Cargo.toml`; for those projects, a `moonproof.toml` at the project root is the same schema, just standalone.

```toml
# Cargo.toml — Rust project layout (recommended)
[package]
name = "my-dapp"
version = "0.1.0"

[package.metadata.moonproof]
moonproof_version = "0.1.0"

[package.metadata.moonproof.toolchain]
compactc = "0.30.0"               # pinned per project, like rust-toolchain.toml

[package.metadata.moonproof.contracts.counter]
source = "contract/counter.compact"
zk_dir = "zk/counter"
embedded_vk = true

[package.metadata.moonproof.networks.localdev]
# All three URLs default from the LocalDev preset; override only if needed.
# expected_chain_id is pinned per preset and checked at .build() time —
# it cannot be overridden in user config.

[package.metadata.moonproof.wallet]
keystore = ".moonproof/keystores/alice.json"
# seed_env intentionally omitted — see RFC 0002's --insecure-seed-from-env policy
```

```toml
# moonproof.toml — non-Rust project layout (TS, Python, etc.)
[project]
name = "my-dapp"
moonproof_version = "0.1.0"

[toolchain]
compactc = "0.30.0"

[contracts.counter]
source = "contract/counter.compact"
zk_dir = "zk/counter"
embedded_vk = true

# (no [networks.*] block needed — defaults apply)

[wallet]
keystore = ".moonproof/keystores/alice.json"
```

The CLI looks for `Cargo.toml` first; if absent or has no `[package.metadata.moonproof]` section, it falls back to `moonproof.toml`. Having both is allowed but discouraged; if both exist, `[package.metadata.moonproof]` wins and the CLI emits a warning.

#### Compactc version pinning — `[toolchain]`

The `[toolchain] compactc = "0.30.0"` field is the project's compactc-version pin. `moonproof build` invokes the version named here regardless of `~/.compact/active-version` (which is a user-global default, overridable per project — same model as `rust-toolchain.toml` over `rustup default`). If the named version isn't installed, `moonproof build` prints:

```
error: project pinned compactc 0.30.0, not installed.
       run: moonproof contract toolchain install 0.30.0
```

This addresses the DX reviewer's "compactc not found at minute 2" cliff: the CLI tells the user exactly what to do, the install path is signed (RFC 0002's hardened installer), and the project's pin is reproducible across machines.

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
| Wallet keystore | `.moonproof/keystores/<name>.json` (Argon2id-encrypted, RFC 0002) | Keystore is the recommended path. `--insecure-seed-from-env` is an explicit opt-in only, never the default. |
| Network ID + chain-id | `undeployed` for localdev, `testnet` / `mainnet` for those presets, **chain-id verified against live node at `.build()`** | Config-name-based gating is bypassable by malicious config; chain-id query against the live node is not. Same `assert_chain_matches` helper RFC 0002's faucet uses. |
| TTL | 1 hour from chain-time-now | Matches `crates/runtime/src/utils/ledger_utils::ttl_one_hour`. |
| Fee balancing | Always on for non-ClaimRewards txs; **fee state queried fresh per tx from chain's `generationless_fee_availability`**, never TTL-cached | Matches the dust-required invariant (`VISION.md` lines 228-232). Wallet-side dust projections drift from chain (`VISION.md:260`); chain is authoritative. Cost: one indexer round-trip per tx, negligible vs proving. |
| DUST grace period | Surfaced as typed `DustNotYetGenerated { ready_at }` error | Freshly-funded wallets have NIGHT but no spendable DUST until 3-hour grace period elapses. Surfacing the timestamp lets callers `sleep_until` or display a wait UX. |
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

**Hard prerequisite**: this RFC's Phase A depends on **RFC 0002's Phase A+B** (`moonproof-keystore` crate including `Secret<T>`, plus the keystore CLI subcommands). The SDK builds on top of the keystore primitive — without it, `wallet_from_keystore(...)` is a stub and the recommended-path samples in this RFC don't compile.

| Phase | Scope | Gate |
|---|---|---|
| **A** | `moonproof-app-sdk` Rust crate — generic `MoonproofClient<P>`, presets with chain-id verify, per-tx fee state, `WalletSnapshot`, `deploy_intent`/`submit`, `deploy_from_ir` (gated on Phase D below for the IrExecutable interpreter) | **RFC 0002's Phase A+B complete** (keystore crate + `Secret<T>`) |
| **B** | First starter template (`counter`) + `moonproof new counter <name>` | A complete |
| **C** | `moonproof build`, `moonproof test`, `moonproof watch` CLI subcommands | B complete; uses RFC 0002's `moonproof env up` (its Phase D) when available, scripts/local-dev as fallback during transition |
| **D** | `IrExecutable` interpreter — walks `runtime-ir.json` `Statement`/`Expression` body IR, executes pre-expanded vm-ops via `midnight_onchain_runtime::QueryContext`, dispatches witness calls. Validates against the registry fixture (parity gate: produces byte-identical `UnsubmittedCallTxData` to the hand-written `RegistryExecutable`). | `crates/runtime-ir` shipped (already done) |
| **E** | `moonproof deploy`, `moonproof call`, `addresses.json` plumbing — uses `client.deploy_from_ir(...)` from Phase D | C + D complete |
| **F** | `escrow` and `multi-contract` templates | E complete; flushes out non-counter use cases |
| **G** | `moonproof migrate` placeholder + ledger version bump tooling | F complete |

A→E is the MVP. The IR-driven path (D + E) gives `moonproof call <contract> <circuit>` against any contract without per-contract Rust code, which is what makes the CLI actually useful before RFC 0004's typed clients ship. RFC 0004 lands later as **typed sugar** over the dynamic surface — `deploy_typed::<Counter, CounterClient>()` is `deploy_from_ir(...)` plus generated typed wrappers, not a separate code path. F adds confidence that the framework holds for non-trivial contracts. G is opportunistic — only relevant when the chain bumps a ledger version.

### Forward-pointer: RFC 0005 (observability and operations) is a sibling, not a successor

The DX review surfaced day-30 productivity gaps that this RFC does not address: deterministic deployment addresses (Soroban-`--alias`-style), `moonproof tx <hash>` (decode ops/fees/witnesses), `moonproof contract inspect <alias>` (current ledger state), `moonproof call --dry-run`, `moonproof console` REPL, reorg / mempool-eviction semantics, logging redaction policy. Those are the operational surface — what dapp authors reach for once the framework is live in production.

A future **RFC 0005 — observability and operations** owns that surface. It is sequenced after this RFC's Phase D (the typed-deploy + call surface needs to exist before observability can build on it) but before this RFC's Phase E (the templates benefit from showing the observability surface in context). Out of scope here; named here so it doesn't get lost.

## Risks and honest tradeoffs

### Frameworks hide knobs that some apps need

The whole point of the framework is to hide six providers behind a builder. Some apps will outgrow that:

- A custom KMS-backed signing flow that needs to inject a non-default `WalletProvider`.
- A multi-tenant service where each request uses a different wallet (the SDK's "one client = one wallet" model is wrong for that shape).
- A service that wants to share a single sync loop across many calls (the SDK's pull-on-demand model is wasteful here).

**Mitigation: explicit escape hatches that don't leak secrets.** Every level of the SDK exposes the underlying primitives. `MoonproofClient::providers() -> Arc<ContractProviders>` returns the L1 bundle, and `MoonproofClient::snapshot().await -> WalletSnapshot` returns an owned, redacted, FFI-safe view. Callers who outgrow the SDK can grab the raw primitives without rewriting from scratch — but they cannot accidentally print or serialize a secret in the process. The original draft's `wallet_state() -> &FacadeState` accessor was removed because it leaked unredacted secrets across both the lifetime boundary (forced `Arc<RwLock<...>>` plumbing internally) and the FFI boundary (UDL/NAPI host code could print the seed). Users who genuinely need the full `FacadeState` rebuild it themselves from the providers bundle — explicit consent for an explicit risk.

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

1. ~~**Do we ship `moonproof.toml` or piggyback on `Cargo.toml`?**~~ **Resolved**: Cargo.toml metadata for Rust projects, standalone `moonproof.toml` for non-Rust hosts. See "Project config" section above.
2. **Does `moonproof new` clone from a git repo or vendor templates in the CLI binary?** Embedded templates (in the binary) are reproducible offline; git-cloned templates are easier to update. Anchor vendors; Foundry uses a remote `forge install` model. Lean toward vendoring for the v1 ship — keeps the CLI hermetic.
3. **How does the SDK handle multiple `MoonproofClient` instances in one process targeting different networks?** Each client owns its own provider bundle and chain-id assertion, so there is no global state to collide on. Worth a regression test (`two_clients_different_networks_dont_cross_state`).
4. ~~**Should the SDK ship a "deploy from compactc output without writing a `ContractExecutable`" path?**~~ **Deferred to RFC 0004** (typed bindings).
5. ~~**What's the keystore format?**~~ **Resolved**: defined in RFC 0002 (Argon2id + AES-GCM, seed-only payload, AAD-bound metadata, `Secret<T>` plaintext type).
6. ~~**Does the framework take a stance on `compactc` version pinning?**~~ **Resolved**: yes, via `[toolchain] compactc = "<version>"` in project config. Pin enforced at `moonproof build`.
7. **Should `moonproof watch` invoke the proof server in-process or assume it's already running?** In-process is more ergonomic but adds a dependency on `moonproof-prover`'s embedded mode. Existing moonproof users already start the proof server externally via the harness — match that pattern.
8. **Does `client.deploy_intent()` need a `--dry-run` mode that returns the predicted state diff without proving?** This straddles RFC 0003 (the API) and the future RFC 0005 (operations surface). Lean toward "yes, but its implementation is RFC 0005 work."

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
| 2026-04-25 | **Generic `MoonproofClient<P = DefaultProviders>` instead of `Arc<dyn ContractProviders>` baked into the type** (post-review revision) | Rust-engineer review flagged: `Arc<dyn ...>` forces dynamic dispatch even when provider set is statically known. `sqlx::Pool<DB>` pattern: generic for Rust users, dyn-erased `DefaultClient` alias for FFI exposure. Best of both. |
| 2026-04-25 | **`client.snapshot() -> WalletSnapshot` replaces `wallet_state() -> &FacadeState`** (post-review revision) | Two reviewers (Rust engineer + Security) flagged independently: borrowed `&FacadeState` forces internal `Arc<RwLock<...>>` that contends with refresh, AND leaks unredacted secret material across FFI. Owned, redacted, FFI-safe snapshot is the correct shape. Users who genuinely need full `FacadeState` rebuild it via `client.providers()` — explicit consent for explicit risk. |
| 2026-04-25 | **`deploy()` is now `deploy_intent() + submit()` underneath, with `deploy()` as convenience** (post-review revision) | Rust-engineer review flagged: collapsed deploy is hostile to testing, observability, and tx composition. Two-phase form gives natural cancellation point for FFI bindings, lets users inspect/compose unproven txs, lets RFC 0005 build dry-run on top. Convenience preserved for the simple case. |
| 2026-04-25 | **DUST fee state queried fresh per tx, never TTL-cached** (post-review revision) | Blockchain-protocol review flagged: wallet-side `available_dust` projection drifts from chain (`VISION.md:260`); chain's `generationless_fee_availability` is the only authoritative source. TTL-caching maximizes drift. New typed `DustNotYetGenerated { ready_at }` error gives callers a `sleep_until` UX for the 3-hour grace period. One indexer round-trip per tx is negligible vs proving cost. |
| 2026-04-25 | **Network presets verified by chain-id query against live node** (post-review revision) | Security review surfaced: malicious `moonproof.toml` could declare `[networks.localdev]` with `node_ws` pointing at mainnet — config-name-based gating is bypassable. Same `assert_chain_matches` helper RFC 0002's faucet uses. `Custom` preset requires `expected_chain_id` explicitly — no escape hatch. |
| 2026-04-25 | **`wallet_from_genesis_seed()` requires `LocalDev` preset and `feature = "test-helpers"`** (post-review revision) | Blockchain reviewer flagged: a `wallet_from_genesis_seed()` shipped in production builds is a footgun on testnet/mainnet. Compile-time exclusion via feature flag + runtime refusal on non-`LocalDev`. Genesis seed `0x00..01` is local-dev only by design (`crates/wallet/src/testing.rs:86-88`). |
| 2026-04-25 | **`[package.metadata.moonproof]` in `Cargo.toml` is the primary config; `moonproof.toml` is the non-Rust fallback** (post-review revision) | DX reviewer + Architect both flagged: maintaining `Cargo.toml` + `moonproof.toml` + `rust-toolchain.toml` is the configuration sprawl Foundry/Anchor users push back on. Soroban does it correctly. Single config file for Rust projects; `moonproof.toml` only when no `Cargo.toml` exists. |
| 2026-04-25 | **Compactc pinned per project via `[toolchain] compactc = "<version>"`** (post-review revision) | DX reviewer flagged the "compactc not found at minute 2" cliff. Project pin (`rust-toolchain.toml`-style) + clear "run: moonproof contract toolchain install <version>" diagnostic when missing. Reproducible across machines. |
| 2026-04-25 | **Phase A depends on RFC 0002's Phase A+B (keystore crate)** (post-review revision) | Architect review flagged: original drafts had RFC 0003 referencing `wallet_from_keystore(...)` while the keystore format was "open question 5" in RFC 0003 and authoritatively defined in RFC 0002. Shipping 0003 first would force a format break for early adopters. Phase plans now interlock explicitly. |
| 2026-04-25 | **Forward-pointer to RFC 0005 (observability and operations)** added | DX review surfaced day-30 productivity gaps (deterministic addresses, `tx`/`inspect`/`dry-run`/`console`, reorg semantics, log redaction) that this RFC doesn't address and shouldn't try to. Naming the future RFC keeps the gap tracked without expanding scope. |
| 2026-04-25 | **`client.deploy_from_ir(json, witnesses)` parallel to `client.deploy(executable)`** | The patched compactc fork ships `runtime-ir.json` (RFC 0004's canonical input) and the `crates/runtime-ir` Rust consumer is already shipped (10 round-trip tests across all 7 fixtures). Adding `deploy_from_ir` as a sibling SDK method unblocks two things: (1) `moonproof call <contract> <circuit>` becomes a real CLI subcommand without per-contract Rust code, by reading runtime-ir.json's `circuits[].arguments[]` for arg decoding; (2) RFC 0001's UniFFI surface gets a useful dynamic-loading entry point before RFC 0004's typed clients ship. RFC 0004's typed clients become sugar over `deploy_from_ir` — same execution path, different ergonomics. The Phase plan now explicitly carries an `IrExecutable` interpreter phase (D); RFC 0004 codegen still lands later as typed-method generators on top. |

## Cross-references

- [`docs/RULES.md`](../RULES.md) — §1 (no silent scaffolding), §3 (read source first), §6 (Rust core, thin wrappers), §9 (pin upstream versions), §11 (load-bearing tests), §14 (no project tracking in code). All bind this RFC.
- [`docs/VISION.md`](../VISION.md) — phase plan; this RFC slots in post-Phase 7 alongside RFC 0001. The "what moonproof is becoming" section names the JS-replacement story this RFC is the developer-facing layer of.
- [`docs/HANDOVER.md`](../HANDOVER.md) — current state baseline. Phase 7 is shipped; this RFC depends on that.
- [`docs/rfcs/0001-multi-language-ffi-bridges.md`](0001-multi-language-ffi-bridges.md) — sibling RFC. The relationship is documented above ("Cross-RFC interaction"). Independent ship orders.
- [`crates/runtime/src/lib.rs`](../../crates/runtime/src/lib.rs) — L1, the existing primitives the SDK builds on.
- [`crates/runtime-ir/`](../../crates/runtime-ir/) — typed Rust consumer for compactc's `runtime-ir.json` (already shipped). The SDK's `deploy_from_ir` API reads runtime-ir.json via this crate, then constructs an `IrExecutable` (Task #6, Phase D) that implements `ContractExecutable` for the runtime.
- [Patched compactc fork — `salamaashoush/compact:feat/json-ir-emitter`](https://github.com/salamaashoush/compact/tree/feat/json-ir-emitter) — emits `compiler/runtime-ir.json` next to the existing TypeScript outputs. Schema spec at `compact/doc/runtime-ir.md`. Verified against all moonproof fixtures + OwlID production contracts.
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
