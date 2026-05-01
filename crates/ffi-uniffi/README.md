# `moonproof-ffi-uniffi`

Multi-language host bindings for Moonproof, generated via UniFFI. The
crate compiles to a `cdylib` (`libmoonproof_ffi.so` / `.dylib` /
`.dll`) plus a hand-rolled `staticlib` for `xcframework`-style packing,
and ships a companion `uniffi-bindgen` binary so the binding-generator
version is pinned in lockstep with the crate's UniFFI version.

> **Audit-surface property (RFC 0001 §Decisions).** This README is the
> definitive enumeration of the FFI surface. Every public type, free
> function, callback interface, and Object exposed across host
> bindings is listed below, grouped by module. Anything reachable to a
> host but not in this list is a documentation gap — file an issue.

## Why UniFFI (and where Node.js sits)

UniFFI gives us a single Rust source of truth driving Python, Kotlin,
Swift, Go, and .NET bindings. Each binding sees the same surface, the
same callback semantics (`Send + Sync` enforced), the same Tokio
executor (selected per `#[uniffi::export(async_runtime = "tokio")]`),
and the same error shape. Node.js intentionally stays on NAPI-RS (in
`packages/native-*`) — UniFFI's Node bindgen is "early development"
upstream, and NAPI-RS is the proven path for that ecosystem.

## Module layout

The surface is declared via UniFFI proc-macros (`#[uniffi::export]`,
`#[derive(uniffi::Record)]`, `#[derive(uniffi::Enum)]`,
`#[derive(uniffi::Object)]`, `#[derive(uniffi::Error)]`,
`#[uniffi::export(callback_interface)]`). There is no `.udl` file —
the bindgen reads the cdylib's embedded metadata.

```text
src/
├── lib.rs                       — crate root, namespace functions
├── error.rs                     — every FFI-facing error enum
├── keystore.rs                  — SecretBytes + SigningProvider callback
├── prover.rs                    — Prover + IrSource + ProofResult
├── node.rs                      — Polkadot NodeClient + SubmissionStream
├── indexer.rs                   — HTTP IndexerClient
├── indexer_queries.rs           — 24 governance / SPO / epoch queries
├── indexer_subscriptions.rs     — 9 typed GraphQL-WS subscription Objects
├── runtime.rs                   — runtime value types + LoggerProvider
├── runtime_providers.rs         — 6 provider callback interfaces + bundle
├── runtime_builtin_providers.rs — 6 built-in providers + builder
├── runtime_entry_points.rs      — deploy_from_ir + DeployedFromIr handle
├── runtime_bundled.rs           — typed handles for shipped contracts
├── runtime_ir_introspection.rs  — typed introspection over runtime-ir.cbor
├── runtime_maintenance.rs       — submit_*_vk_tx / submit_replace_authority_tx
├── runtime_state.rs             — ContractRuntimeState + fold_contract_actions
└── wallet/
    ├── abstractions.rs          — NetworkId / ProtocolVersion / SyncProgress
    ├── address.rs                — MidnightBech32m + variant addresses
    ├── balancer.rs               — UnshieldedBalancer
    ├── dust.rs                   — DustState + sync-progress accessors
    ├── dust_balances.rs          — dust balances projections
    ├── dust_ledger.rs            — build_dust_*_intent + sign + finalize_dust_only
    ├── dust_recipes.rs           — DustGenerationRecipe / DustBalancingRecipe + builders
    ├── dust_sync.rs              — replay_hex_dust_events / spend_coins / decode_dust_event
    ├── facade.rs                 — FacadeState composition
    ├── facade_registration.rs    — build_*registration_recipe + RegistrationParams
    ├── facade_submission.rs      — fetch_chain_parameters + submit_finalized
    ├── facade_swap.rs            — build_init_swap_recipe + SwapInputs/Options/Keys
    ├── facade_sync.rs            — fold_*_ticks + fold_dust_events
    ├── facade_transfer.rs        — build_transfer_recipe + sign + balance_dust_fee
    ├── hd.rs                     — HD wallet derivation
    ├── midnight_keys.rs          — ZswapSecretKeys / Dust{Public,Secret}Key
    ├── proving.rs                — finalize_unproven_transaction (prove + seal)
    ├── shielded.rs               — ShieldedState + transfer recipe
    ├── shielded_balances.rs      — shielded balances projections
    ├── shielded_ledger.rs        — build_shielded_offer / _transaction
    ├── shielded_sync.rs          — decode_zswap_event / replay_hex_zswap_events
    ├── testing.rs                — FundedTestWallet + GENESIS_MINT_WALLET_SEED_HEX
    ├── types.rs                  — TokenType / SimpleCoin / TransactionCostModel
    ├── unshielded.rs             — UnshieldedState + transfer recipe
    └── unshielded_sync.rs        — decode_and_extract_for_owner / synthesize_claim
```

## Public surface — per-module index

The lists below name every UniFFI-exposed entity. Names follow Rust's
snake_case for free functions and PascalCase for types; per-language
casing is bindgen-determined.

### Crate root — `lib.rs`

- `moonproof_version() -> String`
- `proof_versions() -> Vec<String>`

### Errors — `error.rs`

Errors are typed enums with per-variant `details: String` fields. The
`details` field name is load-bearing — it dodges Java/Kotlin's
`Throwable.message` collision under uniffi-bindgen-kotlin.

- `ProverError` — `EnvSetup` / `SrsFetch` / `ZkirParse` / `Check` /
  `Prove` / `Deserialization` / `Internal` variants.
- `WalletError` — `Mnemonic` / `SeedLength` / `InvalidSeed` /
  `Derivation` / `KeyOutOfBounds` / `Bech32` / `InsufficientFunds` /
  `AmountOverflow` / `UtxoNotFound` / `InvalidUpdateStatus` /
  `InvalidTokenType` / `SigningFailed` / `Serialization` /
  `InvalidAmount` / `DustReplay` / `DustSpend` / `Dust` /
  `UnshieldedSync` / `ShieldedOffer` / `ShieldedSync` / `Io`.
- `NodeClientError` — `Connection` / `Subscription` /
  `SubmissionFailed` / `Other`.
- `IndexerError` — `Http` / `Schema` / `NotFound` / `WebSocket`.
- `SigningError` — `Refused` / `Hardware` / `Internal`.
- `RuntimeError` — `Runtime` (single variant; the runtime crate's
  flattened error surface).

### Secrets + signing — `keystore.rs`

- `SecretBytes` Object — `from_plaintext(bytes)`, `len()`,
  `is_empty()`, `expose()`.
- `SigningProvider` callback interface (`Send + Sync` mandated by RFC
  0001's Schnorr nonce-reuse defense). Method: `sign(payload)`.
- `ParallelSigningProvider` callback interface — opt-in variant with
  the same `sign(payload)` shape. Hosts implement this *instead of*
  `SigningProvider` when their signer is provably thread-safe; the
  two traits are intentionally distinct so a host can't accidentally
  upgrade a serial implementation to parallel by flipping a flag.
- `sign_payloads(provider, payloads) -> Vec<bytes>` — RFC-mandated
  serial-by-default driver. Tested per-binding under
  `tests/bindings/<lang>/test_concurrent_signing.*`.
- `sign_payloads_parallel(provider, payloads) -> Vec<bytes>` —
  parallel variant for hosts implementing `ParallelSigningProvider`.
  Output order matches input order regardless of completion order.

### Prover — `prover.rs`

- `Prover` Object — `new()`, `parse_zkir(json)`, `circuit_k(json)`,
  `fetch_srs(k)`, `check_preimage(zkir, preimage)`,
  `prove_preimage(preimage, key_material?, binding_input?)`.
- `IrSource` Object — `k()`.
- `ProofResult` Record — `proof: bytes`, `duration_ms: u64`,
  `k: u8`, `pi_skips: Vec<Option<u32>>`.

### Node client — `node.rs`

- `NodeClient` Object — `new(url)`, `send_midnight_transaction(tx) -> SubmissionStream`,
  `send_and_wait_for(tx, stage)`, `get_genesis()`.
- `SubmissionStream` Object — `next() -> Option<SubmissionEvent>`.
- `Genesis` Record — `transactions: Vec<bytes>`.
- `SubmissionStage` Enum — `Submitted / InBlock / Finalized`.
- `SubmissionEvent` Enum — `Submitted / InBlock / Finalized` variants
  carrying tx + tx_hash + (where applicable) block_hash + block_height.
- Helpers: `submission_stage_as_tag(stage)`,
  `submission_event_stage(event)`, `submission_event_tx_hash(event)`.

### Indexer client — `indexer.rs`

- `IndexerClient` Object — `new(base_url)`, `block(offset?)`,
  `transactions(offset)`, `contract_action(address, offset?)`,
  `zswap_merkle_tree_collapsed_update(start, end)`,
  `dust_commitment_merkle_tree_update(start, end)`,
  `dust_generation_merkle_tree_update(start, end)`.
- Records: `Block / BlockRef / Transaction / RegularTransactionData /
  ContractAction / ContractBalance / DustLedgerEventRaw /
  MerkleTreeCollapsedUpdate`.
- Enums: `BlockOffset / TransactionOffset / ContractActionOffset /
  ContractActionKind / TransactionKind`.

### Indexer queries — `indexer_queries.rs`

24 free functions exposing every governance / SPO / epoch / committee
query the indexer's GraphQL surface offers, plus connect/disconnect
session helpers. Three of these carry a `query_` prefix
(`query_dust_generation_status`, `query_dust_generations`,
`query_pool_metadata`) because uniffi-bindgen-go's PascalCase mapping
otherwise collides them with their same-named return Records.

### Indexer subscriptions — `indexer_subscriptions.rs`

Nine typed GraphQL-WS subscription Objects, each with an `async next()`:
`BlockSubscription / ContractActionSubscription /
DustGenerationsSubscription / DustLedgerEventSubscription /
DustNullifierSubscription / ShieldedNullifierSubscription /
ShieldedTxSubscription / UnshieldedTxSubscription /
ZswapLedgerEventSubscription`.

### Runtime value types — `runtime.rs`

- Newtype Records: `PrivateStateId / BlockHash / TransactionId /
  TransactionHash / CircuitId`.
- Records: `Zkir / ProverKey / VerifierKey / ZkConfig /
  UnshieldedBalance / RuntimeUnshieldedUtxo / FinalizedTxData /
  Fees`.
- Enums: `TxStatus / SegmentStatus / ContractStateQueryAt /
  ContractStateStreamStart / LogLevel`.
- `LoggerProvider` callback interface — `log(level, message)`.

### Runtime providers — `runtime_providers.rs`

Six callback interfaces hosts implement directly; each comes with an
internal `*Adapter` bridging to the runtime crate's Rust trait:

- `ZkConfigProvider` (`get_zkir / get_prover_key / get_verifier_key / get`)
- `ProofProvider` (`prove_tx`)
- `MidnightProvider` (`submit_tx`)
- `WalletProvider` (`balance_tx / coin_public_key / encryption_public_key`)
- `PrivateStateProvider` (14 methods covering scoped state CRUD,
  signing-key management, and encrypted import/export)
- `PublicDataProvider` (8 methods — streams intentionally not exposed;
  hosts use the typed indexer subscription Objects above)

`ContractProviders` Object bundles the six providers + an optional
`LoggerProvider`.

### Built-in providers — `runtime_builtin_providers.rs`

Six built-in implementations that hosts can pass to the bundle
without writing the corresponding callback:

- `FacadeWalletProvider` — stateless balancer + zswap pubkeys.
- `FileSystemZkConfigProvider` — `compactc` artifact tree on disk.
- `InMemoryPrivateStateProvider` — HashMap-backed, encrypted
  import/export.
- `IndexerPublicDataProvider` — Midnight indexer over HTTP/GraphQL.
- `MoonproofProofProvider` — wraps the FFI `Prover`.
- `NodeClientMidnightProvider` — wraps the FFI `NodeClient`.

`ContractProvidersBuilder` Object lets each slot be filled with either
a built-in (`use_*`) or a host callback (`set_*`); `build()`
validates every slot is populated and returns a `ContractProviders`
bundle.

### Runtime entry points — `runtime_entry_points.rs`

The cross-FFI dynamic-loading primitive RFC 0001 §Architecture mandates:

- `Witnesses` callback interface (`Send + Sync`; sibling to
  `SigningProvider` per the parallel-callback safety rule).
- `RuntimeIrHandle` Object — parses `runtime-ir.cbor`. Constructors:
  `from_json(s) / from_path(p)`. Methods: `provable_circuit_ids /
  witness_names / to_json` (plus the introspection methods listed
  in the next section).
- `deploy_from_ir(ir, providers, witnesses, options) -> DeployedFromIr`
- `find_deployed_from_ir(ir, providers, witnesses, options) -> DeployedFromIr`
- `DeployedFromIr` Object — `address()`, `call(circuit_id, args_json, options) -> CallResult`
- Records: `DeployFromIrOptions / FindFromIrOptions / CallOptions /
  PersistentStateEntry / WitnessInvocation / CallResult`.

### Runtime IR introspection — `runtime_ir_introspection.rs`

Typed inspection over a parsed IR. Methods on `RuntimeIrHandle`:
`contract_metadata / circuit_signatures / witness_signatures /
native_signatures / ledger_fields / descriptor_entries /
descriptor_by_name / constructor_json / constructor_arguments`.
Records: `ContractMetadata / ArgumentSignature / CircuitSignature /
WitnessSignature / NativeSignature / LedgerFieldInfo /
DescriptorEntry`.

Free helpers: `type_descriptor_kind(json)`,
`type_descriptor_name(json)`. Recursive enum tails (`TypeDescriptor`,
`Expression`, `Statement`, `VmInstr`) ride as JSON strings — the
architectural trade-off is documented in the module header.

### Bundled contracts — `runtime_bundled.rs`

Typed FFI handles for the four shipped reference contracts, each with
its own deploy / find / call methods: `Counter / Registry / Mint /
Vault`.

### Maintenance + utility helpers — `runtime_maintenance.rs`

- `MaintenanceFeeBalancingConfig` Object — dust state + dust secret
  key + current/ttl timestamps; passed `None` to skip fee balancing
  entirely.
- `submit_insert_verifier_key_tx(providers, options) -> FinalizedTxData`
- `submit_remove_verifier_key_tx(providers, options) -> FinalizedTxData`
- `submit_replace_authority_tx(providers, options) -> FinalizedTxData`
- `ttl_one_hour_secs(current_time_secs) -> u64`
- `contract_address_to_hex(address) -> String`

### Per-contract runtime state — `runtime_state.rs`

- `ContractRuntimeState` Object — per-contract client-side state.
  Constructors: `new(address, initial_state)` (post-deploy fast path),
  `from_observed(expected_address, tick)` (indexer first-tick path).
  Accessors: `address_hex / address / current_state /
  last_observed_tx_id / last_observed_block_height`.
- `fold_contract_actions(state, ticks) -> ContractRuntimeState` —
  replays a batch of `ContractActionTickRaw` ticks into the state.
- `decode_contract_state_hex / encode_contract_state_hex` — hex codec
  round-trip helpers matching the indexer's `contractAction.state`
  wire convention.

### Wallet — `wallet/`

The TS reference wallet's surface, ported. Key Objects:

- `ShieldedState / UnshieldedState / DustState` — Mutex-wrapped state
  machines with chain-event applicators (`apply_offer /
  apply_failed_offer / apply_collapsed_update /
  apply_update / apply_failed_update`).
- `FacadeState` — composition of the three sub-wallets.
- `ZswapSecretKeys / DustSecretKey / DustPublicKey / DustParameters`
  — key material handles.
- `MidnightBech32m / ShieldedAddress / ShieldedCoinPublicKey /
  ShieldedEncryptionPublicKey / UnshieldedAddress / DustAddress`
  — address types.
- `HDWallet` — BIP-32 derivation.
- `TokenType / SimpleCoin / TransactionCostModel` — ledger value types.
- `ShieldedTransferRecipe / TransferRecipe` (unshielded) — opaque
  recipe handles produced by `build_*_transfer_recipe`.

Free functions for balances projections (`shielded_*` /
`dust_*`), recipe builders, and address helpers.

Shielded `ShieldedState` exposes derived helpers + chain-event
applicators directly: `is_pending_spend`, `commitment_for`,
`all_coin_nonces`, `apply_collapsed_update`, `apply_offer`,
`apply_failed_offer`, `watch_for`. Free function
`shielded_nullifier_for(coin_bytes, secret_keys)` derives a
nullifier without a state handle.

Shielded ledger adapter (no proving): `build_shielded_offer(state,
secret_keys, recipe, segment)` + `build_shielded_transaction(offer,
network)` + `serialize_finalized_shielded_transaction(tx)`.

Proving bridge (`wallet/proving.rs`):
`finalize_unproven_transaction(tx_bytes, prover) -> bytes` — single-step
prove + seal for the wallet sub-wallet path. Takes the pre-prove signed
transaction bytes that `build_shielded_transaction` /
`build_dust_transaction` (forthcoming) / `build_transaction`
(unshielded) and the facade builders emit; returns the wire-format
bytes the node accepts. Same `MoonproofProofProvider` the contract
runtime uses — contract-call key resolution stays consistent across
both pipelines when a `FileSystemZkConfigProvider` is attached.

Shielded sync (no proving): `decode_zswap_event(hex)` +
`replay_hex_zswap_events(state, keys, hex_events)`.

Unshielded sync (no proving):
`unshielded_decode_and_extract_for_owner(tx, owner, token?)` +
`unshielded_synthesize_claim_rewards_utxo(tx, target_owner)`.

Dust state lifecycle: `is_pending`, `apply_failed`,
`revert_transaction`, plus the free `dust_state_restore` rebuild
helper.

Dust recipes (`wallet/dust_recipes.rs`): pure record types
(`DustGenerationRecipe` / `DustBalancingRecipe` / `DustRegistrationSpec` /
`CoinWithFee`) + builders (`build_dust_generation_recipe`,
`compute_fee_balancing_recipe`, `find_available_segment_id`,
`next_segment_id_after`). The `compute_fee_balancing_recipe` driver
takes a `DustFeeEstimator` callback so hosts wire the merged-fee
estimation closure their pipeline already owns.

Dust event replay + spend (`wallet/dust_sync.rs`):
`decode_dust_event(hex_event)` round-trips one indexer-side event
into canonical tagged bytes; `dust_state_apply_events_with_changes` /
`replay_hex_dust_events` drive a batch of hex blobs into the
`DustState` and return per-tx `DustStateChangesBytes`;
`dust_state_spend_coins(state, sk, coins, current_time_secs)`
materializes one tagged-serialized
`DustSpend<ProofPreimageMarker, InMemoryDB>` per input — exactly the
shape `build_dust_balancing_intent` consumes.

Dust ledger adapter (`wallet/dust_ledger.rs`): registration intents
(`build_dust_generation_intent`), balancing intents
(`build_dust_balancing_intent`), single- + multi-key signing
(`sign_dust_intent`, `sign_dust_intent_multi`), signed transaction
assembly (`build_dust_transaction`), no-spend finalize
(`finalize_dust_only_transaction`), the
`serialize_signed_dust_transaction` /
`serialize_finalized_dust_transaction` round-trip helpers, and
`dust_used_segment_ids` for picking a balancing-intent slot.
Spend-bearing finalize goes through
`wallet/proving::finalize_unproven_transaction`.

Facade transfer composition (`wallet/facade_transfer.rs`):
`build_transfer_recipe(state, outputs, keys, options)` orchestrates
shielded + unshielded transfers and optionally merges a dust-fee
balancing intent. `sign_transfer_recipe(recipe, signing_key_bytes)`
populates unshielded-offer signatures (idempotent on already-signed
recipes). `balance_dust_fee(dust_state, dsk, base_tx, ...)` exposes
the standalone fee balancer reusable by tests + advanced flows. The
`primary_segment_id()` constant matches the wallet crate's
`PRIMARY_SEGMENT_ID = 1`. Records: `ShieldedTokenTransfer`,
`UnshieldedTokenTransfer`, `TransferSigningKeys`, `TransferOptions`,
`UnprovenTransactionRecipe`. Enum: `CombinedTokenTransfer` (Shielded
or Unshielded variant).

Facade submission (`wallet/facade_submission.rs`):
`fetch_chain_parameters(indexer_url)` async-pulls dust + cost-model
parameters from the indexer's `block(None)` query;
`submit_finalized(client, bytes, options)` async-submits wire-format
bytes through an FFI `NodeClient` and waits for the chosen
`SubmissionStage`; `serialize_finalized_transaction(recipe)` is the
round-trip helper for the wire bytes. Records: `ChainParameters`,
`FinalizedTransactionRecipe`, `SubmissionOptions`. The
`finalize_recipe` step lives at `wallet/proving::finalize_unproven_transaction`
— same input shape, same `MoonproofProofProvider`.

Facade swap (`wallet/facade_swap.rs`): `build_init_swap_recipe(state,
shielded_leg_bytes?, unshielded_leg_bytes?, keys, options)` merges
caller-built unbalanced legs and optionally attaches a dust-balancing
intent. Records: `SwapInputs` (with `SwapInputAmount` entries),
`SwapOptions`, `SwapSigningKeys`. `pay_fees` defaults to `false` —
swaps usually go through a DEX pool / bridge contract that pays its
own fees.

Facade registration (`wallet/facade_registration.rs`):
`build_registration_recipe(state, night_utxos, dust_receiver, params)`
and `build_deregistration_recipe(state, night_utxos, params)` produce
signed registration intents wrapped in a `SignedRegistrationRecipe`.
Records: `RegistrationParams`, `SignedRegistrationRecipe`,
`UnsignedRegistrationRecipe` (forward-looking — included for HSM
integration parity with the wallet crate's surface; no FFI function
currently produces it).

Facade sync (`wallet/facade_sync.rs`): one-shot drains for each
sub-wallet's subscription stream. `fold_unshielded_ticks(state,
owner, ticks)` advances the facade-owned unshielded `SyncProgress`
and replays each tx through the unshielded sub-wallet;
`fold_shielded_ticks(state, secret_keys, ticks)` delegates to the
shielded sub-wallet's existing replay; `fold_dust_events(state,
secret_key, event_hex_blobs, current_time_secs)` returns per-tx
`DustStateChangesBytes` (received_utxos / spent_utxos /
source_bytes — all tagged-serialize bytes, since the wallet's
`DustStateChanges` doesn't itself implement `Serializable`).

Testing: `FundedTestWallet.genesis(network)` /
`FundedTestWallet.from_hex_seed(hex, network)` +
`genesis_mint_wallet_seed_hex()`.

### Provider safety properties — RFC-mandated invariants

- **`Send + Sync` on every callback interface.** UniFFI's
  `#[uniffi::export(callback_interface)]` requires this; we declare
  it explicitly on `SigningProvider` and `Witnesses` because their
  Schnorr-nonce-reuse / parallel-witness-call safety stories depend on
  hosts not assuming single-threaded invocation. Tested per-binding
  under `tests/bindings/<lang>/test_concurrent_signing.*`.
- **Secrets cross as opaque interfaces, never as records.** See
  `SecretBytes` in `keystore.rs` — secrets ride as `Arc<SecretBytes>`
  Objects so host languages get destructor semantics that align with
  the underlying `moonproof_keystore::Secret<T>`'s zero-on-drop.
- **No 128-bit integers in FFI signatures.** `u128` / `i128` / `I256`
  are surfaced as decimal strings and parsed via `Display` / `FromStr`.
  Hosts use their native bignum (Python `int`, Java/Kotlin
  `BigInteger`, Swift `Decimal`, Go `*big.Int`).
- **Storage-bound midnight types ride as tagged-serialize bytes.**
  `ContractState<InMemoryDB>`, `Transaction<...>`, `CoinInfo`,
  `QualifiedInfo`, `Offer`, `ContractAddress`, `SigningKey` etc. are
  not directly UniFFI-marshalable. The orphan-rule pattern: opaque
  byte-wrapper Records (`ContractStateBytes` /
  `ContractAddressBytes` / `SigningKeyBytes`) serialize on send and
  deserialize on receive via `midnight_serialize::tagged_serialize` /
  `tagged_deserialize`.

## Per-binding maturity

| Binding | Bindgen     | Status                                                      |
|---------|-------------|-------------------------------------------------------------|
| Python  | first-party | Generated, smoke + concurrent-signing + contract suite pass |
| Kotlin  | first-party | Generated, smoke + concurrent-signing + contract suite pass |
| Swift   | first-party | Generated, smoke + concurrent-signing + contract suite pass |
| Ruby    | first-party | Skipped — bindgen lacks callback-interface support upstream |
| Go      | NordSecurity| Generated, smoke + concurrent-signing + contract suite pass |
| .NET    | NordSecurity| Generated, BLOCKED upstream (bindgen caps at UniFFI 0.29.4)  |
| Node.js | NAPI-RS     | Lives in `packages/native-proof` (separate package layout)   |

## Build + test

```sh
cargo build --workspace --lib
./scripts/generate-bindings.sh    # regenerates Python / Kotlin / Swift / Go / .NET
./scripts/test-bindings.sh        # per-binding smoke + cross-binding contract
```

## Release

```sh
cargo xtask release-bindings 0.2.0           # bumps + tags
cargo xtask release-bindings --dry-run 0.2.0 # preview without committing
```

`scripts/release-bindings.sh` rewrites the workspace
`[workspace.package].version`, the per-NAPI-RS-package `Cargo.toml` +
`package.json` versions, the Python `pyproject.toml` `[project].version`,
and pins every `optionalDependencies` to the same value. Pushing the
resulting tag triggers every publish workflow:

| Channel       | Workflow                  | Output                                |
|---------------|---------------------------|---------------------------------------|
| npm           | `publish.yml`             | `@moonproof/native-proof` + `@moonproof/sdk` |
| npm           | `publish-native.yml`      | `@moonproof/native-{wallet,runtime,indexer}` |
| PyPI          | `publish-python.yml`      | `moonproof-X.Y.Z-py3-none-<plat>.whl` (six platforms) |
| Maven Central | `publish-kotlin.yml`      | fat JAR (Maven Central staging — promote via Sonatype UI) |
| GitHub Release| `publish-swift.yml`       | `moonproof.xcframework.zip` + `Package.swift` rewrite |
| GitHub Release| `publish-go.yml`          | per-platform tarballs (`moonproof-go-vX.Y.Z-<platform>.tar.gz`) |

Kotlin / Swift / Go don't have static versions in their manifests —
the publish workflows derive the version from the tag at run time, so
the release script doesn't need to touch them.

.NET (NuGet) is BLOCKED upstream — `uniffi-bindgen-cs` caps at UniFFI
0.29.4 while we target 0.31.x. Auto-resumes on the next bindgen
release; no NuGet workflow ships until then.

Ruby is intentionally skipped per RFC §"Maturity / risk profile" —
`uniffi-bindgen-ruby` lacks callback-interface support upstream.

The `tests/bindings/<lang>/` harnesses exercise the binding's own
surface; `tests/contract/<lang>/` runs every scenario in
`tests/contract/scenarios.json` against every binding so divergence
between bindings surfaces as a single test failure naming the
diverged language.
