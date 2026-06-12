# Moonproof — Vision and master tracker

> **Read this first.** This document is the single source of truth for what moonproof is, why it exists, and what's been done. Update when scope shifts or load-bearing facts are learned.

## What moonproof is becoming

A **fully native Rust SDK for the Midnight blockchain**, with a NAPI-RS bridge so JS consumers (Node, Bun) get the same surface at native speed.

The endgame is a drop-in replacement for the entire `@midnight-ntwrk/*` JavaScript stack — proof generation, indexer queries, contract interactions, wallets, addresses, and transaction building — without the WASM boundary. JS apps that today depend on `midnight-js`, `wallet-sdk`, or `midnight-js-http-client-proof-provider` should be able to swap to `@moonproof/*` packages and get a measurable performance boost.

### Why

1. **Performance**. Native Rust beats wasm-bindgen significantly: no WASM VM startup, no JS↔WASM marshaling, native SIMD/threading, direct memory access.
2. **No JS sidecar required**. Today, Rust services that touch Midnight have to spawn a Node sidecar to call the JS SDK. Moonproof eliminates that — Rust-native services use `moonproof-*` crates directly.
3. **Single source of truth across runtimes**. The same Rust crates power native Rust apps, Node/Bun apps via NAPI, and (eventually) browser apps via WASM — but the algorithm only lives once.
4. **Open ecosystem coverage**. midnight-js is the official SDK; moonproof is the alternative for projects that want native-first or polyglot-friendly tooling.

### What "fully replace all JS runtime" means

Concretely: every responsibility currently held by a `@midnight-ntwrk/*` JS package gets a moonproof equivalent.

| JS package | Moonproof equivalent | Status |
|---|---|---|
| `@midnight-ntwrk/midnight-js-http-client-proof-provider` | `crates/proof-server` + `packages/sdk` (HTTP) | ✅ Shipped |
| `@midnight-ntwrk/midnight-js-indexer-public-data-provider` | `crates/indexer-client` (28 queries + 2 mutations) | ✅ Shipped (dust + unshielded subscriptions landed; remaining subscriptions deferred) |
| `@midnight-ntwrk/wallet-sdk-hd` | `crates/wallet::hd` | ✅ Shipped |
| `@midnight-ntwrk/wallet-sdk-capabilities/balancer` | `crates/wallet::balancer` | ✅ Shipped |
| `@midnight-ntwrk/wallet-sdk-address-format` | `crates/wallet::address` | ✅ Shipped |
| `@midnight-ntwrk/wallet-sdk-abstractions` | `crates/wallet::abstractions` | ✅ Shipped (subset) |
| `@midnight-ntwrk/wallet-sdk-unshielded-wallet` | `crates/wallet::unshielded` | ✅ State + recipe + ledger adapter + submission + chain-state sync (Sync slice) |
| `@midnight-ntwrk/wallet-sdk-shielded-wallet` | `crates/wallet::shielded` | ✅ State + balances + transacting + ledger adapter + sync + integration tests (live-harness read side + offline full ZK pipeline). Live submission skips on empty-coin harness — see HANDOVER Open Questions §1 |
| `@midnight-ntwrk/wallet-sdk-dust-wallet` | `crates/wallet::dust` | ✅ State + balances + transacting + ledger adapter + sync + live-harness integration (lands InBlock) |
| `@midnight-ntwrk/wallet-sdk-node-client` | `crates/node-client` | ✅ Shipped |
| `@midnight-ntwrk/wallet-sdk-facade` | `crates/wallet::facade` | ✅ State + transfer + swap-composer + registration + submission + sync drains |
| `@midnight-ntwrk/midnight-js-contracts` | `crates/runtime` (Compact contract orchestration) | ✅ Shipped (port complete) — counter / mint / vault / registry executables; deploy + call + maintenance + sync driver + custom-token shielded transfer + AES-256-GCM private-state export/import |
| Subscriptions across the above | WebSocket layer in `crates/indexer-client` | ✅ All 9 subscriptions: blocks, contractActions, dustGenerations, dustLedgerEvents, dustNullifierTransactions, shieldedNullifierTransactions, shieldedTransactions, unshieldedTransactions, zswapLedgerEvents |

NAPI bindings (`packages/native-*`) and the consolidated TS SDK (`packages/sdk`) get extended in lockstep with each Rust crate that lands.

## Repos in the picture

All cloned siblings of `moonproof` under `/home/sashoush/Workspace/`.

| Repo | Path | Role | Pinned to |
|---|---|---|---|
| **moonproof** | `Workspace/moonproof` | This project | `main` |
| **midnight-ledger** | `Workspace/midnight-ledger` | Rust ledger crates we depend on | branch `ledger-8` (currently `v8.1.0-rc.1`) |
| **midnight-indexer** | `Workspace/midnight-indexer` | GraphQL indexer; we vendor its v4 schema | `main` |
| **midnight-node** | `Workspace/midnight-node` | Substrate node — pallet `midnight` error-code table (`ledger/src/versions/common/types.rs::impl From<LedgerApiError> for u8`), runtime API, and tx-pool validation logic | `main` |
| **midnight-js** | `Workspace/midnight-js` | TS SDK reference for `indexer-client` and contract flow | `main` |
| **midnight-wallet** | `Workspace/midnight-wallet` | TS wallet-sdk reference for the wallet port | `main` |
| **midnight-local-dev** | `Workspace/midnight-local-dev` | docker-compose dev network; we vendor its `standalone.yml` | `main` |
| **compact** | `Workspace/compact` | Compact language compiler (Scheme) — relevant when porting `midnight-js-contracts` | `main` |

Refresh upstream caches with `git -C <repo> fetch --all && git -C <repo> pull --ff-only`.

## Pinned versions

Cargo workspace deps (in `Cargo.toml`):

- All `midnight-ledger.git` deps: `branch = "ledger-8"`. **Don't switch this back to `main`** — moonproof tracks the ledger-8 line, which matches the harness images.
- Published Midnight ZK crates: `midnight-zk-stdlib = "^1.0"`, `midnight-proofs = "^0.7"`, `midnight-curves = "^0.2"`, `midnight-circuits = "^6.0"`.

Harness images (in `harness/standalone.yml`):

- `midnightntwrk/proof-server:8.0.3`
- `midnightntwrk/indexer-standalone:4.0.1` (GraphQL v4 schema)
- `midnightntwrk/midnight-node:0.22.3`

When upstream bumps these, refresh together: `scripts/sync-local-dev.sh && scripts/sync-indexer-schema.sh`, then `cargo update -p midnight-ledger` and `cargo test --workspace`.

## Architecture at a glance

```
                  ┌────────────────────────────────────────────────┐
                  │  JS apps (Node, Bun, Deno) — drop-in replacement│
                  │  for @midnight-ntwrk/*                          │
                  └────────────────────────┬────────────────────────┘
                                           │ NAPI-RS (native) + WASM (browser fallback)
                                           ▼
   packages/sdk      ←── packages/node-proof, native-wallet (TBD), native-client (TBD)
        │
        │ Rust callers (anyone using moonproof in pure Rust) ──┐
        ▼                                                       ▼
   ┌────────────────────────────────────────────────────────────────────────┐
   │                            crates/                                     │
   │                                                                        │
   │  prover ─┬─ proof-backend ── proof-server (Axum HTTP, port 6300)       │
   │          │                                                             │
   │          ├─ wallet  (HD, balancer, address, unshielded, shielded, dust,│
   │          │           facade) ←── exposes the moonproof_wallet API      │
   │          │                                                             │
   │          ├─ indexer-client (GraphQL v4 over reqwest)                   │
   │          │                                                             │
   │          ├─ node-client (TBD — submission RPC to midnight-node)        │
   │          │                                                             │
   │          ├─ runtime (TBD — Compact contract orchestration)             │
   │          │                                                             │
   │          ├─ test-fixtures (shared integration-test harness)            │
   │          │                                                             │
   │          └─ app (Dioxus desktop GUI for the proof server)              │
   └─────────────────────────────────────┬──────────────────────────────────┘
                                         │
                       midnight-ledger Rust crates (ledger-8 branch)
              ledger ─ zswap ─ onchain-runtime ─ transient-crypto ─ base-crypto ─ …
```

The harness (`harness/standalone.yml`) brings up node + indexer + proof-server containers locally. Integration tests skip when it's down.

## Phase plan

| Phase | Scope | Status | Tests |
|---|---|---|---|
| **0 — Proof server** (pre-existing) | `prover`, `proof-backend`, `proof-server` | ✅ | (existing) |
| **1 — Indexer client** | Full v4 GraphQL surface (28 queries + 2 mutations) | ✅ | indexer-client lib + 4 ignored integration |
| **2.0 — Wallet foundations** | `hd`, `balancer`, `types`, `error`, `address`, `abstractions` | ✅ | 65 |
| **2.1 — Unshielded state** | UTXO state machine (available/pending) | ✅ | 25 |
| **2.2 — Unshielded transacting (recipe)** | Pure-logic transfer recipe builder | ✅ | 14 |
| **2.3 — Unshielded ledger adapter** | TransferRecipe → midnight-ledger Intent + sign + serialize | ✅ | 6 unit + 3 pipeline + 1 ignored chain |
| **2.4 — Funded-wallet submission** | Seed wallet from genesis, submit real tx, confirm via indexer | ✅ | 5 unit + 1 ignored regression-gate |
| **3 — Shielded wallet** | Zswap local state + sync + transacting | ✅ | 50 unit + indexer parser + 2 integration tests (offline full-ZK-pipeline + live-harness read-side; live submission skips on empty-coin harness, see HANDOVER Open Questions §1) |
| **4 — Dust wallet** | Fee accounting + DUST generation lifecycle | ✅ | 40 unit + 7 indexer ws + 1 live-harness integration test (`funded_transfer_with_dust_fee_reaches_in_block` — lands InBlock) |
| **5 — WalletFacade** | Orchestrator: transfer/swap/finalize/submit/sign + cost-model fetch | ✅ | 35 unit + live-harness integration (genesis_submission drives the refactored facade path; shielded_submission exercises the shielded-leg facade path) |
| **6 — Subscriptions** | WebSocket / graphql-ws on `crates/indexer-client` | ✅ Shipped (all 9 subscriptions landed) | Per-stream parser units + one handshake smoke per subscription against the live harness |
| **7 — Contract runtime** | Compact contract deploy/call (port of `midnight-js-contracts`) | ✅ Shipped (port complete) | 224 unit (runtime crate) + 5 live-harness end-to-end tests: `contract_deploy_and_call_reaches_in_block`, `mint_then_genesis_wallet_observes_shielded_coin`, `sync_driver_observes_state_advance`, `maintenance_tx_reaches_in_block`, `registry_two_calls_round_trip_private_state`. Plus offline pipeline tests for vault deposit + withdraw covering the `ContractInputContext` wiring. Hand-written `ContractExecutable` impls for counter / mint / vault / registry covering all four classic contract shapes (stateless, output-emitting, input-spending, stateful-with-witness). Byte-compatible AES-256-GCM private-state export/import. `#[derive(MoonproofContract)]` macro is the one remaining breadth addition — tracked in HANDOVER. |
| **7a — Providers ergonomics refactor** ([the providers-ergonomics refactor](rfcs/0005-providers-ergonomics-refactor.md)) | Typestate `bon::Builder`, capability traits + `Providers` super-trait, generic `ContractProviders<P, D, Z, F, W, M>` + concrete `ErasedProviders` for FFI, typed `UnprovenTx` / `ProvenTx` / `FinalizedTx` phases | ✅ Shipped (commits `0fc408e` ← `20720b2` ← `94c9b0b`) | 936 passing, 3 newly-ignored (circuit-bearing call-tx unit tests need real ZK prover; harness integration covers them) |
| **8 — Node submission client** | RPC client to midnight-node for tx broadcast | ⏳ | — (overlaps with 2.4) |

Test totals as of last update: see HANDOVER.md.

## Lessons learned (append-only)

Sticky facts discovered while building. Don't re-derive these.

### Contract-runtime test scaffolding

- **`AlignedValue` has no `Default` impl.** To construct an empty value (e.g. for mock circuit-call data in tests), use `AlignedValue::concat(std::iter::empty::<&AlignedValue>())`. Don't try `AlignedValue { value: vec![], alignment: vec![] }` — `Value` and `Alignment` are not raw `Vec`s.
- **`Atom` does not exist as a top-level type in `midnight_base_crypto::fab`.** The closest analogue is the `AlignmentSegment::Atom` enum variant. If you need to pattern-match alignment segments, use the enum.
- **`SigningKey` doesn't expose `as_bytes()` publicly.** To compare two `SigningKey`s for equality in tests (e.g. assert that the deploy-time key was correctly threaded into a `set_signing_key` call), compare their `verifying_key()` outputs, which derive `PartialEq`.
- **`clippy::type_complexity` fires on nested `Mutex<Option<Tuple>>` style fields** even when the type is only used in one place. Adding a one-line `type Foo = ...;` alias is the standard workaround. Don't `#[allow]` the lint — the alias is also better for readability.
- **`SocketsRng + SeedableRng` import requirement**: the `from_seed` constructor on `StdRng` only resolves when `rand::SeedableRng` is in scope. Tests that use `StdRng::from_seed([0xN; 32])` need an explicit `use rand::SeedableRng;` even though `rand::rngs::StdRng` itself is fully qualified.
- **TS `vi.mock('../module')` has no Rust analogue.** Tests that depend on mocking a single intermediate function (TS pattern: `vi.mock('../unproven-call-tx')` to bypass real circuit execution) are most cleanly ported by routing through the real path against the counter fixture's constructor output, then scripting downstream stages (e.g. `watch_for_tx_data` returning a chosen `TxStatus`). The shared `crates/runtime/src/test_helpers.rs` hosts the standard scripted providers; reach for it instead of inlining mocks per file.
- **`UnsubmittedCallTxData` requires concrete state to construct.** For pure offline tests of identity / cache logic, an `i32` or `()` private-state type works fine; the call-tx data structure carries the contract state separately. The `transaction.rs` test mod uses `i32` private states with placeholder `ContractState::new(StateValue::Null, ...)` to keep the offline tests independent of the counter fixture's real constructor output.
- **`ContractMaintenanceAuthority::default()` produces an EMPTY committee** (`new()` returns `committee: vec![], threshold: 1, counter: 0`). If your `ContractExecutable::initialize` returns a state seeded with `ContractMaintenanceAuthority::default()`, the deployed contract has **no maintenance authority** and every maintenance tx (insert-vk, remove-vk, replace-authority) will fail with `caller's verifying key is not in the on-chain committee`. The bug is hidden in normal contract calls because circuit calls don't validate the authority. Fix: in `unproven_deploy_tx::create_unproven_deploy_tx_from_keys`, after `executable.initialize(...)` returns, override `init.initial_contract_state.maintenance_authority` with `{ committee: vec![signing_key.verifying_key()], threshold: 1, counter: 0 }` before passing to `build_contract_deploy`. The split is canonical: the executable owns data + operations + VK shape; the deploy flow owns the per-deployer authority binding (same pattern as TS `partialContractState` + `assembleContract` in `createUnprovenLedgerDeployTx`).
- **`ContractOperation` field layout**: the struct (versioned `[v4]`) carries a single `v2: Option<VerifierKey>` field — note the version-name mismatch (struct is v4, field is v2). Use the public accessor `ContractOperation::latest()` which returns `Option<&VerifierKey>`; **don't** reach for `op.v3.verifier_key` — there is no `v3` field, only `v2`.
- **AES-256-GCM private-state export/import** uses PBKDF2-HMAC-SHA256, not scrypt. The wire format is `base64( [version u8 || salt[32] || iv[12] || tag[16] || ciphertext] )`. V1 (100k iterations) is import-only for legacy interop; V2 (600k iterations) is the only thing this codebase emits. The `pbkdf2` and `aes-gcm` crates work fine, but `aes_gcm` 0.10 still uses `generic-array` 0.14, which emits deprecation warnings on `from_slice` calls — pin the warning suppression at the call site (`#[allow(deprecated)]` on `Cipher::encrypt` / `decrypt_with_key`) and revisit when bumping.
- **PBKDF2's `pbkdf2()` returns `Result<(), Error>` but failure is impossible** for a fixed 32-byte output and a non-empty password — it can only error on an output length the digest can't produce, which we constrain to 32 bytes statically. Propagate via `.expect("PBKDF2 with a 32-byte key length is infallible")` rather than threading the error type through the otherwise-infallible `Cipher::derive_with_salt` constructor.
- **AES-GCM importer must collapse all decryption failures into a single generic error** (matching TS `ExportDecryptionError`). Distinguishing "wrong password" from "corrupted ciphertext" creates an oracle attack surface — both must produce the same error type at the public API boundary. The internal `StorageEncryptionError` enum keeps typed variants for diagnostics, but the importer's API surface (`InMemoryPrivateStateProvider::import_private_states`) collapses them via `decrypt_failed_error()`.

### Live-harness fee-balancing on a fresh reset

- **Genesis wallet's qualified dust UTXOs take time to surface after a fresh `moonproof dev reset`.** The first ~30 seconds of a fresh harness run can return `Wallet(InsufficientFunds { token: "dust" })` from `deploy_contract` even though dust events are flowing through the indexer subscription. The dust events arrive but the qualified set (matured UTXOs the balancer can spend) lags. Workaround: wrap the first deploy in a retry loop that waits ~30s on InsufficientFunds, re-syncs the dust state, and retries (up to 4 attempts is plenty). The `maintenance_tx_reaches_in_block` live tests demonstrate the pattern via `Harness::deploy_counter_with_dust_retry`.
- **`Harness::rng()` re-seeded across deploy + maintenance-tx is wrong.** Seeding with the same harness seed twice produces the same byte stream, which collides with whatever the deploy already consumed (signature randomness, deploy-time signing key when not caller-supplied). Either thread one rng across deploy + downstream txs, or — when a tx genuinely needs fresh entropy (e.g. generating a new authority key for `replace_authority`) — use `rand::thread_rng()` for that specific value.

### BIP32 / HD

- The wallet's BIP44 path is `m/44'/2400'/account'/role/index`. `2400` is Midnight's coin type. **Account is hardened; role and index are NOT.**
- Roles match the TS reference exactly: `NightExternal=0`, `NightInternal=1`, `Dust=2`, `Zswap=3`, `Metadata=4`. The numeric mapping is portable across implementations.
- BIP32 over secp256k1 is byte-for-byte compatible with `@scure/bip32` (the TS reference). Verified by `hd::tests::bip32_test_vector_1_interop` — derivation at `m/0'/1/2'/2/1000000000` from the canonical test seed yields the published private key. **If that test ever breaks, wallets seeded from the same mnemonic across moonproof and `@scure/bip32` will produce different keys** — strict regression gate.

### Balancer / fee accounting

- Greedy + counter-offer loop, ported 1:1 from `@midnight-ntwrk/wallet-sdk-capabilities/balancer`.
- Fee-token outputs and non-fee-token outputs are accounted differently. **Don't simplify this** — the rule is: for non-fee tokens, the output overhead is debited from the native imbalance explicitly; for fee tokens, the overhead is baked into the output's face value (recipient nets `face - overhead`).
- A native-token excess smaller than `output_fee_overhead` is unbalanceable — the balancer correctly errors `InsufficientFunds` rather than silently leaking to fees.
- All amounts use `i128` (signed). Realistic Midnight supplies never approach `i128::MAX`, but signedness is required for imbalance math (negative = we owe).
- Imbalances use `IndexMap` so iteration order is deterministic — load-bearing for reproducible tx builds.

### midnight-ledger Rust API gotchas

These cost real session time the first time around. Don't repeat the pain.

- **`Intent<S, P, B, D>` for unshielded uses `S = Signature` from the start, NOT `S = ()`**. The `()` SignatureKind is for the proving phase, not the unsigned-state phase. Ref: `midnight-ledger/ledger/tests/intent.rs:85`.
- **`Intent::sign` returns `Self`** — type doesn't change, only the `signatures` array contents do. There is no separate `Unsigned` vs `Signed` Intent type at the Rust level.
- **`PedersenRandomness = EmbeddedFr`** (alias). Compiler errors show the resolved name.
- **`UserAddress` is private in `midnight_ledger::structure`** — must be imported from `midnight_coin_structure::coin`.
- **`Intent::sign` silently truncates** — internally uses `inputs.iter().zip(signing_keys)`, which silently drops keys or inputs from the tail when the lengths differ. This produces an Intent with mismatched signatures that only fails at `well_formed` time. Moonproof's `sign_intent` adds a pre-validation guard. **Don't remove this guard.** Ref: `crates/wallet/src/unshielded/ledger_adapter.rs::sign_intent`.
- **`tagged_serialize` takes 2 args** (value, writer). Earlier docs may show 3 args including a NetworkId — that's a different API path or older.
- **`D = InMemoryDB`** throughout moonproof. Don't introduce per-call DB types — keep it concrete.
- **For unshielded-only transactions, `segment_id > 0`** (not 0). Use `1` or generate randomly.
- **No proving step** is needed for pure unshielded transactions — only contract calls require `Intent::prove`.

### Ledger token type

- Native NIGHT is the constant `midnight_coin_structure::coin::NIGHT` (an `UnshieldedTokenType`, not a `CoinTokenType` enum variant — wrap with `CoinTokenType::Unshielded(NIGHT)` only when the enum is needed).
- Custom tokens are `UnshieldedTokenType(HashOutput([u8; 32]))` — 32-byte hash, not arbitrary length.
- Moonproof's `TokenType` is a hex string. The `to_ledger_token_type` adapter accepts the aliases `native`, `night`, `NIGHT`, `Night`, `NATIVE` (case-insensitive) and maps them to `NIGHT`. Anything else is parsed as a 64-char hex string.

### Indexer GraphQL

- The indexer is **read-only**. There is no submission mutation. Submission goes to the node directly (`ws://node:9944` Substrate-style RPC).
- GraphQL interfaces require `__typename` on every selection. Forgetting this produces a `graphql_client` codegen error — see how `contract_action.graphql` selects `transaction { __typename hash }`.
- `@oneOf` input types (e.g. `BlockOffset`, `TransactionOffset`, `ContractActionOffset`) are generated as Rust enums by `graphql_client`, not structs.
- Custom scalars (`HexEncoded`, `DustAddress`, `CardanoRewardAddress`, `ViewingKey`) are aliased per-module as `String`. `Unit` is aliased as `serde_json::Value`.
- `Float` schema fields (e.g. on `RegisteredStat.dparam`, `StakeShare.live_saturation`) are not `Eq`-comparable — wallet types using them are `PartialEq`-only.

### Compact compiler

- `compactc` is a **Scheme binary** (Chez Scheme), not Rust. It's invoked as a subprocess.
- It emits both TS/JS (using `@midnight-ntwrk/compact-runtime`) AND raw `.zkir` files + proving keys. The ZKIR path is runtime-agnostic — moonproof can consume ZKIR directly for proving without touching the TS output.
- Compilation has no Node.js dependency; only the (optional) compiled-contract TS output does.

### Node submission (Substrate)

- Midnight tx submission is a Substrate **unsigned extrinsic** `pallet_midnight.send_mn_transaction(Vec<u8>)`. The Midnight tx bytes carry all required signatures (Intent sigs + ZK proofs) — there is no Substrate keypair involved, and no `signAndSend`. Ref: `midnight-wallet/packages/node-client/src/effect/PolkadotNodeClient.ts:121-144`.
- Transport is WebSocket JSON-RPC on port 9944 (`ws://127.0.0.1:9944` for the local harness). Submission/status subscription uses `author_submitAndWatchExtrinsic`.
- Substrate tx-pool status events collapse to three wallet-level events: `Submitted` (for `Ready/Future/Broadcast/Retracted`), `InBlock`, `Finalized`. Terminal-error statuses (`FinalityTimeout/Usurped/Dropped/Invalid`) fail the stream.
- Genesis retrieval: `chain_getBlock(genesisHash)` → filter extrinsics where `section == "midnight" && method == "sendMnTransaction"` → each extrinsic's `args[0]` is a Midnight tx bytes (`Vec<u8>`). That's the initial-chain-state bootstrap source.
- BIP44 NightExternal 32-byte output feeds `SigningKey::from_bytes(&bytes)` directly — no hash, no transform. The TS `createKeystore` stores raw BIP44 bytes, hex-encodes on call, and the wasm `signData` parses them via plain (untagged) `SigningKey::deserialize`, which reads exactly 32 bytes. Ref: `midnight-ledger/base-crypto/src/signatures.rs:194-216`, `midnight-wallet/packages/unshielded-wallet/src/KeyStore.ts:65`. Moonproof's `signing_key_from_bytes` is already correct.
- Substrate dev seed `0x00...01` (32 bytes) is the genesis mint wallet — has pre-minted NIGHT at block 0. All other test accounts are funded by a transfer from this wallet via the same `send_mn_transaction` extrinsic. Ref: `midnight-local-dev/src/index.ts:GENESIS_MINT_WALLET_SEED`, `midnight-local-dev/src/funding.ts:transferNight`.
- **subxt 0.50 API gotchas**:
  - `from_insecure_url` is the right entry point for `ws://localhost` (subxt refuses plaintext URLs via `from_url` by default).
  - To decode a pallet call's args, use `ext.decode_call_data_fields_unchecked_as::<(Vec<u8>,)>()` — NOT `decode_call_data_as::<Vec<u8>>()`. The latter tries to match the *outer* root-Call enum against `Vec<u8>` and fails with "Unexpected variant".
  - subxt's `TransactionStatus::InBestBlock(info)` / `InFinalizedBlock(info)` carry a block hash but not a block number. Call `info.at().await` to get a `ClientAtBlock` and read `.block_number()` from there — one extra RPC per event.
  - `NoLongerInBestBlock` is subxt's label for Polkadot's `Retracted`; we collapse it to `Submitted` since the tx can still land.
  - subxt 0.50 folds `Usurped` into `Dropped` with a message string; moonproof preserves the distinction at the ledger-semantic layer only if we parse the message.

### Wire format (submission vs. proving)

- `Transaction<Signature, ProofPreimageMarker, PedersenRandomness, Db>` is the **pre-proof / pre-bind** shape — what gets sent to a proof server. `serialize_transaction` handles this.
- `Transaction<Signature, ProofMarker, PureGeneratorPedersen, Db>` is the **wire format** the node's `send_mn_transaction` accepts. `serialize_finalized_transaction` handles this.
- Upgrade path: `.prove(prover, cost_model)` (upgrades `ProofPreimageMarker` → `ProofMarker`) then `.seal(rng)` (upgrades `PedersenRandomness` → `PureGeneratorPedersen`). Both live on the ledger crate.
- For pure-unshielded txs (no `actions`, no `dust_actions`, no `guaranteed_coins`, no `fallible_coins`), `.prove()` never invokes the `ProvingProvider` — a `NoopProvingProvider` that errors on any actual proof request is safe. Lives in `crates/wallet/src/unshielded/ledger_adapter.rs`.
- **Don't use `Transaction::mock_prove()`** for submission-bound txs. Its doc comment says it's for fee computation only: it overwrites `binding_commitment` with `largest_representable`, which produces a tx that passes size checks but fails signature verification.

### ClaimRewards semantics

- `ClaimRewardsTransaction` in the genesis block carries `owner: VerifyingKey`, `value: u128`, `nonce: Nonce`, `kind: ClaimKind`. It does NOT itself create a UTXO — applying it does.
- When the node applies a `ClaimRewards` tx (at block or at genesis), `claim_unshielded` synthesizes the resulting UTXO:
  - `value = claim.value`
  - `owner = UserAddress::from(claim.owner)`
  - `type_ = NIGHT`
  - `intent_hash = OutputInstructionUnshielded { amount, target_address, nonce }.mk_intent_hash(NIGHT)`
  - `output_no = 0`
- Our `scan_transactions_for_owner` walks both directly-created `Standard`-tx outputs AND synthesizes `ClaimRewards`-originated UTXOs by replicating this derivation. That's why we don't need an indexer subscription to bootstrap wallet state from genesis.
- The harness's `indexer-standalone` genesis block has 5 `ClaimRewards` per derived test address (each 50M NIGHT), so the genesis-mint wallet `0x00..01` has a usable 250M NIGHT spendable balance *as soon as the genesis block is imported*.

### DUST is required for any non-ClaimRewards unshielded tx

- Transaction fees are paid in **DUST**, not NIGHT. Midnight's ledger rejects any tx whose DUST in/out doesn't balance post-fee — surfaces as `Malformed(TransactionInvalid::BalanceCheckOutOfBounds)` / subxt error `Invalid transaction with custom error: 138`.
- `ClaimRewards` txs are the only ones whose fees are pre-accounted (from the `unclaimed_block_rewards` pool or the bridge transfer). Everything else needs a real DUST spend.
- The genesis wallet's UTXOs are created by `ClaimRewards` application. They do NOT come with auto-delegated dust generation unless the wallet first registers them via a `DustActions::register_for_dust_generation` intent.
- Implication for integration tests: **no real submission will land in-block without the dust wallet** (port of `wallet-sdk-dust-wallet`). The `genesis_submission_integration` test asserts the exact dust-fee rejection as a regression gate — when the dust wallet is wired up, the assertion flips to asserting `InBlock`.

### Dust accounting — wallet-side projections vs chain-state authoritative

- **`midnight-local-dev` pre-registers the master at startup**: `midnight-local-dev/src/index.ts:131-135` (`buildWalletFromHexSeed` → `registerNightForDust(masterWallet)`) registers all 5 genesis NIGHT UTXOs immediately when the harness starts. Consequence on a running local-dev harness: the chain's `night_indices` already contains those UTXO initial nonces, so any *new* registration tx authored against them returns `available_dust = 0` from `generationless_fee_availability` (filter `!night_indices.contains_key(initial_nonce)` excludes them) and any `allow_fee_payment > 0` triggers `InsufficientDustForRegistrationFee` (173). Tests that need dust should INSTEAD replay `dustLedgerEvents` from id=0 — our wallet's dust pubkey matches the master's by virtue of the same BIP44 seed, so the master's dust UTXOs accrue to us automatically.
- **DustParameters live values**: `night_dust_ratio = 5_000_000_000` (= `5 * SPECKS_PER_DUST / STARS_PER_NIGHT`), `generation_decay_rate = 8_267`, `dust_grace_period = 3 hours`. Hard-coding scaled-down values (e.g. `night_dust_ratio: 5_000`) silently overestimates `allow_fee_payment` by ~6 orders of magnitude and the chain rejects with `InsufficientDustForRegistrationFee` (custom error 173). Always pull from `INITIAL_DUST_PARAMETERS` or `block.ledgerParameters` deserialization.
- **`DustOutput::updated_value` math**: synthetic generation info (used in `estimate_dust_generation`) MUST set `dtime: Timestamp::MAX`, NOT `Timestamp::default()` (= 0). Default-zero immediately enters the decay phase via `tend_phase_12 = min(0, now) = 0`, producing 0 generated value. Use MAX as the "backing-NIGHT not yet spent" sentinel — matches the TS reference's `dtime: undefined` semantics.
- **Substrate `InvalidTransaction::Custom(u8)` mapping** — full table lives at `midnight-node/ledger/src/versions/common/types.rs::impl From<LedgerApiError> for u8` (now vendored as a sibling repo at `Workspace/midnight-node`). Ranges:
  - `0–49`: `LedgerApiError::Deserialization(...)` (e.g. `0 = NetworkId`, `1 = Transaction`, `9 = DustPublicKey`).
  - `50–99`: `LedgerApiError::Serialization(...)` (e.g. `50 = TransactionIdentifier`, `51 = LedgerState`).
  - `100–199`: `LedgerApiError::Transaction(...)` — the interesting ones for wallet debugging:
    - `110–138, 166–177`: `MalformedError` (well-formedness check, pre-apply). Highlights:
      - `123 = InvalidSchnorrProof`, `127 = Zswap`, `138 = BalanceCheckOverspend` (dust-free unshielded tx).
      - `166 = InvalidNetworkId`, `168 = FeeCalculation`, `169 = InvalidDustRegistrationSignature`, **`170 = InvalidDustSpendProof`** (dust ZK proof failed verification), `171 = OutOfDustValidityWindow`, `172 = MultipleDustRegistrationsForKey`, `173 = InsufficientDustForRegistrationFee`, `174 = MalformedContractDeploy`, `175 = IntentSignatureVerificationFailure`.
    - `100–109, 193–200`: `InvalidError` (application-time check). Highlights:
      - `100 = EffectsMismatch`, `102 = ContractNotPresent`, `103 = Zswap`.
      - `193 = ReplayProtectionViolation`, `194 = BalanceCheckOutOfBounds`, `195 = InputNotInUtxos`, `196 = DustDoubleSpend`, `197 = DustDeregistrationNotRegistered`, `198 = GenerationInfoAlreadyPresent`, `199 = InvariantViolation`, `200 = RewardTooSmall`.
  - Rough rule: `1xx` = well-formedness (reject at pool), `19x` = application-time (reject inside block). A tx that moves from `19x` → `1xx` across a bug fix usually means a chain-state problem was fixed but something about the payload's internal consistency (proofs, signatures) is still wrong.
- **Wallet-side `available_dust` projection != chain's view**: our `sum_unregistered_generated_dust` (in `dust::transacting`) computes `dt * rate` from the wallet's local `UtxoMeta.ctime`. The chain's `generationless_fee_availability` does the same math but reads `ctime` from its OWN `utxo_state.utxos`. If the wallet's seeded ctime drifts from the chain's stored value (e.g. because the indexer's `block(0).timestamp` doesn't match the live runtime's block-0 `tblock` after a re-genesis), our `allow_fee_payment` can over-authorize and the chain rejects. Production wallets should derive `allow_fee_payment` from a chain storage query (subxt → `MidnightPallet::LedgerState` → walk `utxo.utxos`).

### Shielded (Zswap) wallet

- **Cost model is zero** for the shielded offer itself (`ShieldedCostModel` in TS has zero input/output overhead). Shielded inputs pay for themselves via the zswap binding commitment; transaction-level DUST fees cover the cost of the zk-proofs + unshielded bookkeeping. When wiring moonproof's balancer for shielded, pass `TransactionCostModel::ZERO` and a synthetic `fee_token` placeholder (never matched, so the fee-token phase of the balancer is a no-op).
- **ZswapSecretKeys.fromSeed(bytes)** on TS corresponds to `midnight_zswap::keys::SecretKeys::from(Seed::from(bytes))` in Rust. The derivation runs domain-separated hashes `midnight:csk` (coin secret key) and `midnight:esk` (encryption secret key, 64-byte uniform-bytes feed), so the zswap `coin_public_key()` is materially different from any other role's raw BIP44 output.
- **ViewingKey** (what the indexer's `connect` mutation expects) is bech32m-encoded as `mn_shield-esk_<network>…`. The payload is the 32-byte output of `encryption::SecretKey::repr()` (via `Serializable::serialize`). TS's `KNOWN_VIEWING_KEY` in `ShieldedTransactions.test.ts` is an example. When the session-id path lands for moonproof's integration tests, add `shield-esk` encoding in `crates/wallet/src/address.rs` alongside the existing `shield-cpk` / `shield-epk` / `shield-addr` types.
- **`Transaction::new(network_id, intents, guaranteed_coins, fallible_coins)`** (in `midnight_ledger::construct`) is the constructor for transactions carrying a zswap offer. The guaranteed offer goes in `guaranteed_coins: Option<ZswapOffer<ProofPreimage, D>>`. This is distinct from `Transaction::from_intents(network_id, intents)` which passes `None` for the offer — the latter is what the unshielded-only path uses.
- **`ZswapOffer::new(inputs, outputs, transient)`** returns `Option<Offer<ProofPreimage, D>>`; `None` means all three lists were empty. Call sites in moonproof's ledger_adapter treat `None` as a bug after any non-empty recipe.
- **`ZswapOutput::new(rng, coin, Some(segment), target_cpk, Some(target_epk))`** attaches both the recipient-addressed encryption ciphertext and the Pedersen binding commitment to the output. `target_epk` is `Option<encryption::PublicKey>`; passing `None` means "no ciphertext, contract-owned output" — use `Some` for user-owned outputs so the wallet on the other side can decrypt and claim.
- **Replay path**: the ledger's `ZswapLocalState` doesn't have a `replay_events` method directly — it's on the `ZswapLocalStateExt` trait defined in `midnight_ledger::semantics`. Import that trait to get `state.replay_events(secret_keys, events)`.
- **Recipient-output watching**: the TS reference's `watchCoins` puts each output coin the wallet produces into `state.pending_outputs` (keyed by commitment). Moonproof's `build_shielded_offer` calls `state.watch_for(coin)` for outputs addressed to the wallet's own coin public key only — recipient outputs addressed elsewhere are not watched (they belong to someone else).
- **`ZswapLocalState::apply_collapsed_update`** rehashes and advances `first_free`; use before replaying events that reference a higher `mt_index` than the wallet has seen, otherwise replay fails with `NonLinearInsertion`.
- **Shielded transactions don't have a `ctime`** the way dust actions do. The "time" a zswap output is bound to is implicit in the Merkle path at spend time (the tree root the spend proof commits to). Nothing on the wallet side passes a ctime for the shielded offer.

### Indexer subscription protocol

- The indexer mounts subscriptions at `ws://host:port/api/v4/graphql/ws` (NOT the same path as the HTTP GraphQL endpoint — it has the `/ws` suffix).
- Subprotocol is the modern `graphql-transport-ws` (https://github.com/enisdenjo/graphql-ws/blob/master/PROTOCOL.md). Set `Sec-WebSocket-Protocol: graphql-transport-ws` during the upgrade. The indexer (`async_graphql_axum::GraphQLSubscription`) accepts both this and the legacy `graphql-ws`; pick the modern one.
- Connection lifecycle: client sends `connection_init` → server responds `connection_ack` → client sends `subscribe` with an `id` → server streams `next` payloads → server sends `complete` (or `error`) when done. Keepalive is via `ping` / `pong` (we always reply `pong` to a server `ping`).
- `Block.timestamp` from the indexer is in **milliseconds**, but `next` payloads' `data` field is unwrapped GraphQL data (we promote nested `errors` to `SubscriptionError::ServerError` before yielding to callers).

### Wallet facade — cross-sub-wallet orchestration

- **Unshielded `TransactionCostModel` must be `ZERO` in facade transfers.** The facade's `build_transfer_recipe` hard-codes `TransactionCostModel::ZERO` for the unshielded leg. Non-zero overheads cause the balancer to emit change outputs that destroy NIGHT — the chain rejects with `InvariantViolation` (custom error 199). Matches the inline comment in `facade/transfer.rs::build_unshielded_leg` and the pre-existing convention in `tests/genesis_submission_integration.rs::cost_model`.
- **Facade leaves the unshielded intent UNSIGNED.** `build_transfer_recipe` returns `UnprovenTransactionRecipe` with the unshielded offer's `signatures` array empty — matches TS `transferTransaction → signRecipe → finalizeRecipe`. Callers must sign before calling `finalize_recipe`; the `facade_transfer_reaches_in_block` integration test runs `sign_unshielded_intents_in_place` as a local helper for the harness case where we hold the signing key directly. HSM callers split the flow at the signature boundary.
- **Segment IDs: 1 for the primary intent+offer, find-free for dust balancing.** The facade's `PRIMARY_SEGMENT_ID = 1` is shared by the unshielded intent (in `intents`) and the shielded offer's internal input/output stamping (in `guaranteed_coins`). These live in disjoint namespaces so reusing `1` is safe. The dust balancing intent goes at `find_available_segment_id(used_intent_segments(&base_tx))` — avoids collision with any pre-existing intents.
- **`Transaction::merge` requires identical `network_id`.** Any merge failure surfaces as `WalletError::Serialization("Transaction::merge failed: ...")`. The facade derives the network label once from `state.network_id()` and threads it through every leg, so mismatches shouldn't happen — but be aware if consumers start mixing facade state with externally-built transactions.
- **Aggregate sync progress is AND-of-strict-complete across sub-wallets.** `FacadeState::is_synced` returns true only when all three sub-wallets are strictly caught up AND each is connected. The `min_applied_index` helper gives the safe-watermark semantics ("every sub-wallet has drained up to at least index N"); `max_highest_index` is diagnostic only because cross-table indexes aren't comparable.
- **The unshielded sub-wallet state is progress-agnostic by design.** `UnshieldedState` carries no `SyncProgress` field — the facade owns it via `unshielded_progress`. This matches the sub-wallet's pure-logic stance (all transitions are `(state, update) -> state` with no I/O) but means the facade must be consulted for the unshielded progress view rather than the sub-wallet.
- **Dust fee estimator uses a deterministic per-call RNG seed.** `facade/transfer.rs::FEE_ESTIMATOR_RNG_SEED` (`0xFE_ED_FA_CE`) seeds an ephemeral `StdRng` inside the fee-convergence loop's dry-run spend. Ephemeral state → deterministic estimator → repeatable fee computation. The caller's `rng` is reserved for the final on-chain-bound materials (nonces, signatures, etc.).
- **`LedgerParameters` fields are `cost_model`, `dust`, `limits`, `fee_prices`, `global_ttl` — NOT `transaction`.** Cost model goes under `.cost_model`, not `.transaction`. Found when wiring `fetch_chain_parameters`; easy to miss because the TS type exposes both paths.
- **Full facade port landed without a `runtime` module.** The TS SDK has a separate `wallet-sdk-runtime` package that owns protocol-version variants and long-lived sync loops. Moonproof's facade keeps its `sync` sub-module to one-shot batch drains (`fold_unshielded_ticks` / `fold_dust_events` / `fold_shielded_ticks`) — the long-lived loop is a future `runtime` crate. The line between the two is important: facade owns composition of the three sub-wallets at a point in time; runtime owns coordination of that composition over time.
- **Facade's `initSwap` is a thin merge-composer for now.** TS `initSwap` delegates to `shielded.initSwap` + `unshielded.initSwap`, both of which produce *unbalanced* offers / intents (the DEX pool fills the counter-delta). Moonproof's sub-wallet recipe builders always emit change, so the facade `build_init_swap_recipe` currently accepts pre-built legs and does the merge + optional dust-balance. Full swap support (unbalanced sub-wallet recipe builders) is a follow-up tracked alongside the contract runtime port.

### Indexer schema / harness version lockstep

- `scripts/sync-indexer-schema.sh` must track the same version that `harness/standalone.yml` pins the `midnightntwrk/indexer-standalone:<tag>` image to. Drift is silent at build time and fatal at runtime (queries reference fields that don't exist on the running server).
- Both now default to `v4.2.0`. When bumping the indexer, bump the script's `DEFAULT_REF` AND the harness image in the same commit, and run the full test suite.
- **Unit gotcha**: the indexer's `Block.timestamp` field is in **milliseconds** since the UNIX epoch, not seconds, despite the schema's `UNIX timestamp` description. Divide by 1000 before feeding into `Timestamp::from_secs`. The symptom of not dividing is `TransactionApplicationError::IntentTtlTooFarInFuture` rejections for every single tx — the TTL lands ~50M years out.
- 4.2.0 bounds `BlockOffset.height` to a `u32` (`0..=4294967295`). Queries/tests using `i64::MAX` or similar will hit a GraphQL parse error; use `u32::MAX` for "far future" sentinels.

### Indexer → runtime public-data-provider boundary

Three gotchas surfaced while porting `@midnight-ntwrk/midnight-js-indexer-public-data-provider` to `crates/runtime/src/providers/indexer_public_data.rs`:

- **`Transaction::prove` takes `&CostModel` (from `midnight_onchain_runtime::cost_model`), NOT `TransactionCostModel` (from `midnight_ledger::structure`).** Two similarly-named types — the runtime uses `INITIAL_COST_MODEL` (a `CostModel`) everywhere that touches proving; `TransactionCostModel::ZERO` is for fee estimation inside the wallet balancer only. Picking the wrong one is an easy mistake; the compile error is clear but the doc pointers are thin.
- **`contract_action(address)` returns the MOST RECENT action for the address, not the deploy.** If a contract has received a call after deploy, the query's top-level payload is the call, not the deploy. A faithful port of `watch_for_deploy_tx_data` needs the 3-case resolver from the TS `DEPLOY_TX_QUERY`: `ContractDeploy → tx`, `ContractUpdate → tx` (treated as deploy), `ContractCall → deploy.tx` (follow the linked deploy). Dropping the `... on ContractCall { deploy { transaction { ... } } }` inline fragment silently returns the call's tx data and the downstream `find_deployed_contract` VK check passes by accident.
- **Indexer `contractActions(address, offset)` subscription replays historic first, then goes live.** Reactive-stream consumers don't need a separate "query historic then subscribe live and dedupe" merge dance — the subscription itself delivers the ordered historic + live stream. The only heavy lifting is resolving `ContractStateStreamStart::{All, Latest, TxId, BlockHeight, BlockHash}` into a `BlockOffset` + optional skip-first for `inclusive: false`. For `Latest` this is one extra `contract_action(address, None)` round-trip to pull the latest block height; for `TxId` one extra `transactions(offset: Identifier)` round-trip to map tx → block height.

### Contract-runtime capstone gotchas

These surfaced while bringing `contract_deploy_and_call_reaches_in_block` from stuck-on-step-7 to a green end-to-end run. Every one of them is a silent failure mode — the pipeline waits/hangs/rejects without a stack trace.

- **`PolkadotNodeClient::send_and_wait_for` returns the Substrate extrinsic hash, NOT the Midnight transaction hash.** The indexer indexes the INNER Midnight hash (sha256 of `tagged_serialize(Transaction)`). Returning the outer extrinsic hash from `NodeClientMidnightProvider::submit_tx` causes `watch_for_tx_data` to poll the indexer forever — the submission succeeded but nothing finds the tx. Fix: compute `sha256(finalized_tx_bytes)` directly (the tagged-serialized bytes are the same bytes `Transaction::transaction_hash()` feeds its hasher; no deserialize needed).
- **`IndexerPublicDataProvider::watch_for_tx_data` must query by `{hash: ...}` offset, not `{identifier: ...}`.** The TS reference's `TX_ID_QUERY` uses `identifier` because TS produces indexer-assigned identifiers at submission time (multiple per tx, one per intent segment). Moonproof's runtime carries the Midnight tx hash through submission — different key. Mixing the two produces an infinite poll loop against an empty result set.
- **`BuiltinResolver` only resolves ZSwap / Dust key-locations.** Contract-call preimages carry `KeyLocation("<circuit_id>")` which is NOT built in. `ProofPreimage::check` fails with "no key material available" unless the resolver has been extended. Fix: `EngineProvingProvider::with_contract_keys(HashMap<String, ProvingKeyMaterial>)` + a `ContractPlusBuiltinResolver` that tries the caller-supplied map first. `MoonproofProofProvider::with_zk_config` pre-loads every call-tx's circuit keys from a `ZkConfigProvider` before proving.
- **Contract calls need a proper partitioned transcript, not `None`/`None`.** Setting `guaranteed_public_transcript: None, fallible_public_transcript: None` on a `ContractCallPrototype` passes `well_formed` locally but fails the ZKIR `check` step with "public transcript input mismatch for input 0; expected: None, computed: Some(N)". The circuit encodes its own op sequence as field elements and cross-checks; an empty transcript trips the check. Fix: build a `PreTranscript` from the gather-mode ops (translated to verify-mode with an `unreachable!` closure for `Op::Popeq` reads, since counter-style circuits emit none) and run `partition_transcripts(&[pre], &INITIAL_PARAMETERS)`. Filter out zero-path `Idx` and zero-n `Ins` ops per the `program_with_results` idiom in `ledger/tests/fallible.rs`.
- **`ResultModeGather::ReadResult = ()`, `ResultModeVerify::ReadResult = AlignedValue`.** Backwards from intuition — Gather mode EXECUTES the circuit off-chain and gathers events (so the op needs no inline result), while Verify mode encodes the expected read value into the op itself so the ZKIR can constrain the on-chain replay against it. Translating Gather → Verify needs the closure `|()| AlignedValue`, not `|AlignedValue| ()`.
- **`contract_deploy` RNG seed must be non-deterministic across runs against a persistent harness.** Both the signing key (when `options.signing_key = None`) and the deploy nonce are drawn from the RNG. A fixed seed produces the same derived contract address; the second deploy attempt trips `TransactionInvalid::ContractAlreadyDeployed`. Integration tests seed from `rand::thread_rng().r#gen::<u64>()` and log the seed for reproducibility.

### Coin-emitting contracts and `zswap_state_to_offer`

Surfaced while landing the mint contract fixture + live-harness mint integration test:

- **The runtime kernel's `effects` array (depth 1 on the VM stack at the start of each query) holds the kernel-effect side-channel.** Indexed via `swap n=0; idx_p [u8(N)]`:
  - `effects[0]` = claimed nullifiers
  - `effects[1]` = claimed Zswap coin receipts (`kernel.claimZswapCoinReceive`)
  - `effects[2]` = claimed Zswap coin spends (`kernel.claimZswapCoinSpend`)
  - `effects[3]` = claimed contract calls
  - `effects[4]` = shielded mints (`kernel.mintShielded`)
  - `effects[5]` = unshielded mints
  - `effects[6]` = unshielded inputs
  - `effects[7]` = unshielded outputs
  - `effects[8]` = claimed unshielded spends
  Don't hand-write the op sequences — `midnight-onchain-runtime::program_fragments` ships pre-defined `kernel_self!`, `kernel_mint!`, `kernel_claim_zswap_coin_spend!`, etc. macros that emit the exact bytes `compactc` produces in JS for each kernel call.
- **`Transaction::new(network_id, intents, Some(offer), HashMap::new())` retargets the offer to segment 0 via `retarget_segment(0)`** — even if the prototype was built for a different segment. The retarget rebuilds the output's value-commitment + last two transcript ops but preserves the `ciphertext` field, so wallet decryption still works. Use `Transaction::new(...)` for offer-attached calls; use `Transaction::from_intents(...)` only when there's no offer.
- **`ContractAddress::custom_shielded_token_type(domain_sep) -> ShieldedTokenType` is the off-chain side of `tokenType(domainSep, kernel.self())`.** The contract address you pass MUST match the address the call targets — for a deployed contract that's `deployed.deploy_tx_data.public.contract_address`. Different addresses produce different colors, so a mint contract's coins are address-namespaced (multiple deployments of the same source produce separate token types).
- **`info.commitment(&Recipient::User(pk))` is the off-chain side of `coinCommitment(coin, recipient)`.** Computed as `persistent_hash(b"midnight:zswap-cc[v1]" || coin.binary_repr || (1u8 || pk.0))` for User recipients. The on-chain transcript embeds the result as a `Cell::push` — meaning the executable must compute it BEFORE building the public-transcript op sequence.
- **`Output::new(rng, &coin_info, segment, &target_cpk, Some(target_epk))` is the standard call.** `target_epk` is `Option<encryption::PublicKey>`; passing `None` produces a contract-owned output (no ciphertext). For user recipients, encrypt with the recipient's `encryption::PublicKey`. The wallet-side `to_ledger_enc_public_key` round-trips a 32-byte serialized public key through `encryption::PublicKey::deserialize` — verify locally that decryption with the original secret key still works after the round-trip (we have a test for this in `zswap_utils::tests::enc_pubkey_byte_roundtrip_preserves_decryption`).
- **The `wallet-indexer` service inside `indexer-standalone` is a separate forward-scanning task that matches transactions against registered viewing keys.** On a long-running harness it can fall behind silently, surfacing 0 relevant ticks even when the on-chain commitment is real. The fault has been definitively traced (see `crates/runtime/tests/debug_decrypt_onchain_mint.rs`): moonproof's pipeline encrypts the output's ciphertext to the wallet's actual `enc_public_key()`, and that ciphertext IS decryptable with the wallet's `encryption_secret_key`. Yet the `wallet-indexer` service writes nothing to its `relevant_transactions` table — and worse, it crashes with `index_wallets_task failed: acquire lock for wallet ID ...: pool timed out while waiting for an open connection`, which `indexer_standalone` treats as fatal (`indexer shutting down`). Workaround: `docker restart midnight-indexer`; on a fresh harness the wallet-indexer often catches up on the first scan. **This is an upstream `midnight-indexer` bug, not a moonproof bug.** Don't chase a phantom encryption-pipeline bug. The live-harness mint test asserts the strong on-chain claim (zswap-tree advance) and treats wallet-side observation as best-effort.
- **The mint contract's constructor (`initialState` in JS) emits zero VM ops** — it just installs an empty `Array` as the initial data and registers the `mint` ContractOperation. `MintExecutable::initialize` skips `run_gather` entirely. Counter's constructor by contrast runs three ops (`push u8(0); pushs u64(0); ins n=1`). Pick based on what the Compact source declares as initial ledger fields — empty contract storage means empty constructor ops.
- **The full `well_formed` check on a contract-call tx requires the contract to be present in the ledger state.** The offline mint pipeline test scopes to round-trip + offer-attachment — `well_formed` would error with `ContractNotPresent` because the deploy hasn't been applied to the standalone `LedgerState` we use in the test. Application-time correctness is the live-harness test's responsibility (`mint_then_genesis_wallet_observes_shielded_coin`).

## Build, test, run

### Cargo

```bash
cargo test --workspace                    # all unit + offline integration tests, no network needed
cargo test --workspace -- --ignored       # network-required integration tests (gracefully skip if harness down)
cargo clippy --workspace --all-targets    # workspace-wide clippy
cargo check --workspace --exclude moonproof-app  # quick check (Dioxus app pulls in heavy deps)
```

### Harness

```bash
moonproof dev start         # bring up node + indexer + proof-server (vendored compose)
moonproof dev status        # quick reachability check
moonproof dev stop          # tear down

scripts/sync-local-dev.sh          # refresh harness/standalone.yml from upstream main
scripts/sync-indexer-schema.sh     # refresh indexer-client/graphql/schema.graphql from upstream main
```

### Bun (for the JS packages)

```bash
bun run build:native               # NAPI native binary
bun run build:wasm                 # WASM binary (wasm32-wasip1-threads)
bun run build:sdk                  # TS SDK
bun run test                       # NAPI + SDK tests
```

## Conventions and discipline

- **Workspace lints**: `unsafe_code = forbid`, `clippy::all = deny`, `clippy::correctness = deny`, `clippy::pedantic = warn`. Don't introduce `unsafe`. Don't suppress pedantic warnings unless there's a clear reason — fix them.
- **Tests for every shipped piece**. No untested code lands. Pure-logic modules get full unit coverage (port the TS test cases when porting a TS module). Integration-only paths get `#[ignore]`-gated tests with `require_local_dev` skip.
- **Vendor, don't depend on sibling checkouts**. Schema (`crates/indexer-client/graphql/schema.graphql`) and harness (`harness/standalone.yml`) are vendored from their upstream repos with refresh scripts. Moonproof builds work with no other repos cloned.
- **Never amend commits, never force-push**. Standard git hygiene.
- **Document gotchas inline AND in this file**. Inline comments help the next reader of the code; the "Lessons learned" section here helps the next reader of the project.

## What's intentionally out of scope (for now)

- **Full browser support beyond proof generation**. The proof-server's WASM target works in browsers, but the wallet hasn't been built or tested for `wasm32-unknown-unknown`. Phase TBD if a use case appears.
- **Mainnet** anything. All testing is against `undeployed` / dev networks. Mainnet would need a security audit pass we haven't scoped.
- **Light-client mode**. Moonproof talks to a full indexer + node; we don't have a "trustless light client" story.

## Pointers to deeper docs

- `crates/wallet/README.md` — wallet crate user-facing docs (HD, balancer, address, unshielded with state + balances + transacting)
- `crates/indexer-client/README.md` — indexer client surface, all 30 operations listed, sync workflow
- `harness/README.md` — vendored compose, refresh workflow
- `README.md` (repo root) — public-facing build/run/test instructions
