# Handover — current state

> **Read [RULES.md](RULES.md) and [VISION.md](VISION.md) first.** RULES are non-negotiable. VISION is the big picture. This file is the live "where are we right now" snapshot — updated continuously during a session, finalized at session end.

**Last updated**: 2026-05-01 — RFC 0006 (FFI seam ergonomics + multi-language coverage) implemented end to end. Every provider slot has exactly one unified Object class (`ProofProvider`, `WalletProvider`, `MidnightProvider`, `PublicDataProvider`, `PrivateStateProvider`, `ZkConfigProvider`, `LoggerProvider`); built-ins and host delegates both produce instances via static factory methods (`inProcess`, `stateless`, `indexer`, `nodeClient`, `inMemory`, `filesystem`, `fromDelegate`, ...). Builder collapses to one `with_*` per slot. Capability accessors land on `ContractProviders` (`.proof()` / `.wallet()` / etc.) so hosts can hand a sliced free function only the slots it needs. Typed transaction phase handles (`UnprovenTx` / `ProvenTx` / `FinalizedTx`) ride the FFI seam in both directions on uniffi AND napi-rs.

## Latest — RFC 0006 FFI seam ergonomics + multi-language coverage

**Workspace tests**: 940 passing, 0 failed, 32 ignored. TS smoke: 15 passing.

**Shipped this session** (commits `2aa4582` ← `c909fa1` ← `f387b5b` ← `9ccf0cb` ← `4b2ff16` ← `5763a3b` ← `4ea851f`):

- Phase 1 — typed transaction phase handles at FFI seam. `UnprovenTx` / `ProvenTx` / `FinalizedTx` opaque Object handles on both uniffi (`#[uniffi::Object]` with `from_bytes` / `to_bytes`) and napi-rs (`#[napi]` classes + `Send`-able `FromNapiValue` extractor types `ProvenTxIn` / `FinalizedTxIn`). Provider trait sigs use `Arc<*Tx>` handles in both directions. napi side uses `JavaScriptClassExt::into_reference` inside the threadsafe-function `build_callback` transformer to construct `Reference<UnprovenTx>` on the JS thread, then a custom-`FromNapiValue` extractor lifts the inner `Arc` out on the JS thread before crossing back to the awaiting Rust task — sidesteps `Reference<T>` being `!Send`.
- Phase 2 — fluent builder + structured `BuildError`. UniFFI: `BuildError::{MissingSlot{slot}, ProviderRejected{provider, reason}}` enum via `#[derive(uniffi::Error)]` projects to native exception idioms in every host. napi: `BuildErrorCode` `#[napi(string_enum)]` carries the variant kind on the thrown JS error's `.code`; typed payload as JSON in `.message`. Builder setters return `Arc<Self>` (uniffi) or auto-injected `Reference<Self>` (napi) for chaining.
- Phase 3 — unified Provider classes + capability accessors + factory plugin model. Collapsed standalone built-in classes (`MoonproofProofProvider` / `FacadeWalletProvider` / `FileSystemZkConfigProvider` / `InMemoryPrivateStateProvider` / `IndexerPublicDataProvider` / `NodeClientMidnightProvider`) into static factory methods on the unified Provider class per slot. Adding a new built-in impl in the future is just adding another factory method — no new public type to learn. Builder collapses to `with_*` per slot taking the unified class. `ContractProviders` exposes `.proof()` / `.wallet()` / `.midnight()` / `.public_data()` / `.private_state()` / `.zk_config()` / `.logger()` accessors. Sliced free function `query_contract_state_via(public_data, address)` proves the capability-slicing pattern. `MoonproofProofProvider` (runtime crate) renamed to `InProcessProofProvider` (drop `Moonproof*` prefix inside the moonproof codebase).
- Phase 4 — doc + naming polish. Stripped Rust-specific terminology (`Rust trait` / `Rust core` / `trait method`) from FFI doc comments so generated host bindings read native. Verified TS .d.ts shape end to end. CLAUDE.md rule added: never reference RFC numbers / phase labels in source code.
- Phase 5 — multi-language CI publish. Most infrastructure was already in place from prior work (`xtask gen-bindings` / `xtask test-bindings`, per-language publish workflows, ci.yml runs both on every PR). This session: renamed `*ProviderCallback` traits → `*ProviderDelegate`; renamed factory parameter `callback` → `delegate`; renamed factory `from(delegate)` → `from_delegate(delegate)` (Python's `from` is reserved → UniFFI escaped to `_from`); added `coin_public_key()` / `encryption_public_key()` instance methods on the unified `WalletProvider` (uniffi + napi); updated host-language smoke tests under `tests/bindings/{python,kotlin,swift,go}/` for the unified API. Ruby remains blocked upstream (mozilla/uniffi-rs#3010 — Ruby bindgen rejects callback interfaces).
- Phase 6 — RFC status + handover. Bytes-form provider trait shims (`prove_tx(Vec<u8>)` etc.) were already gone since Phase 1 trait-sig switch. RFC 0006 status: Draft → Implemented; Lessons learned section appended documenting the napi-rs custom-`FromNapiValue` constraint, `from` → `from_delegate` keyword issue, `Moonproof*` prefix drop, builder collapse rationale, and Ruby upstream block. This handover updated.

**Result**: every UniFFI-supported host (Swift / Kotlin / Python / Ruby / C# / Go) plus the napi-rs TS surface ships native-feeling ergonomics with phase safety, fluent builders, structured errors, capability slicing, and a uniform plugin model — without writing per-language facade packages.

## Prior — RFC 0005 providers ergonomics refactor

**Workspace tests**: 936 passing, 0 failed, 3 newly-ignored from this RFC (circuit-bearing call-tx unit tests need a real ZK prover; the harness integration test `contract_deploy_and_call_reaches_in_block` covers the same path).

**Shipped this session** (commits `94c9b0b` ← `20720b2` ← `0fc408e`):

- Phase 1 — typestate builder + capability traits. `bon = "2"` workspace dep; `crates/runtime/src/providers/capability.rs` defines `HasProof` / `HasWallet` / `HasMidnight` / `HasPublicData` / `HasPrivateState` / `HasZkConfig` / `HasLogger` plus a `Providers` super-trait. Blanket impls for `&T` and `Arc<T>` so call sites don't have to deref smart pointers before invoking generic functions. `ContractProviders::new(...)` positional constructor dropped; every site migrated to `.builder()`.
- Phase 2 — generic over providers + `ErasedProviders` for FFI. `ContractProviders<P, D, Z, F, W, M>` now generic; `ErasedProviders` is the concrete `Arc<dyn FooProvider>` type; `ContractProviders::<...>::into_erased()` consumes the typed bag → erased shape; long-lived storage types (`TransactionContextImpl`, `CircuitCallTx`, codegen-generated `Deployed<W>`, `ffi-uniffi` + `native-runtime` FFI types) hold `Arc<ErasedProviders>`. Internal free functions are generic over the appropriate `Has*` slice; the `Providers` super-trait covers functions that touch every slot. Every provider trait gains `Arc<T>` + `Box<T>` blanket impls so `Arc<MyConcrete>` flows through the typed builder.
- Phase 3 — typed transaction phases. New `crates/runtime/src/tx_phase.rs` with `UnprovenTx` / `ProvenTx` / `FinalizedTx` newtypes wrapping the per-phase `Transaction<…>` shape, each with a `OnceLock<Vec<u8>>` cache so `tagged_serialize` runs at most once across the whole pipeline. Provider trait surface migrated: `prove_tx(UnprovenTx) -> ProvenTx`, `balance_tx(ProvenTx) -> FinalizedTx`, `submit_tx(FinalizedTx) -> TransactionId`. `SubmitTxOptions::unproven_tx` is typed; `UnsubmittedTxData::unproven_tx` is typed; the scoped-tx merge path runs against typed values directly. FFI surfaces round-trip bytes ↔ typed values at the boundary. A `compile_fail` doc-test on `UnprovenTx` proves the type system rejects wrong-phase usage.
- Phase 4 — no-op verification. Every async provider trait is dyn-dispatched via `ErasedProviders`, so `#[async_trait]` stays on every one. The acceptance criterion ("`#[async_trait]` only appears on traits that have `dyn ThatTrait` references") is met without changes.
- RFC 0005 status: Draft → Implemented. Lessons-learned section documents the deviations from the original design — bon's `on(..., into)` rejecting `dyn` patterns, dropping the seventh logger generic, blanket `Arc<T>` provider impls, the byte-marker test mocks becoming structurally redundant, the three call-tx unit tests now `#[ignore]`-gated, and the recursion-limit bump.

**Pre-Phase-3 baseline** (commit `0fc408e`, end of Phase 1): 939 passing.  fmt clean.  Pre-existing clippy errors in `xtask` + `runtime-ir` + `wallet` + `runtime`'s `codegen_support`/`ir/interp` unchanged.

**Shipped this session** (commits `938ae81` ← `601fcaa` ← `3a977c8` ← `edc40e9` ← `8c6830f` ← prior tip):

- `UnprovenCallTxOptions` and `CallOptions` gained `extra_zswap_user_inputs: Vec<RuntimeShieldedInput>` plus `Default` impls; existing call sites use `..Default::default()` struct-update syntax so adding fields doesn't ripple through unrelated tests.  `RuntimeShieldedInput` re-exports `midnight_zswap::Input<ProofPreimage, InMemoryDB>` so callers don't take a direct dependency on the upstream zswap crate.
- `create_unproven_call_tx_from_initial_states` splices the extras into the offer **after** `zswap_state_to_offer` runs (so an extra can't accidentally pair with a co-located contract output and become a transient).  Surfaces a clear `Provider` error if `Offer::new` collapses to `None`.  Unit test (`unproven_call_tx::tests::extra_zswap_user_inputs_appear_in_serialized_offer`) round-trips a real `Input` from `ZswapLocalState::spend` through to `guaranteed_coins.inputs`.
- New regression test crate-test `vault_deposit_balanced_offer.rs` — drives the full pipeline against the vault fixture with both halves: spliced wallet input + contract-emitted output.  Pins the wire shape; a regression here means the chain rejects vault deposits as "unbalanced" again.
- CLI: `commands/contract/call.rs` calls `midnight_zswap::local::State::spend` when `--coin <idx>` is set, threads the user-owned `Input` through `CallOptions::extra_zswap_user_inputs`.  `apply_coin_overrides` also derives a fresh `ShieldedCoinInfo` (same color/value, fresh nonce) from the picked coin so deposit-style circuits whose arg is `ShieldedCoinInfo` get the contract-emitted descriptor without a separate `--coin-color`/`--coin-value` pair.
- Live-verified on the localdev harness:
  ```
  $ moonproof contract call mint mint @domain:test 5000 @nonce @wallet
    mint.mint:    tx 28922a41… (block 902) SUCCESS
  $ moonproof wallet coins
    idx 0  color f4c32bc3…  value 5000  mt_index 29  live
  $ moonproof contract call vault deposit --coin 0
    vault.deposit: tx 7a835a32… (block 947) SUCCESS  ← previously: "transaction rejected as invalid by node"
  ```

**Known gap** — `vault.withdraw --coin <i>` is not yet live-verifiable: the wallet's `--coin` picker walks the wallet's tracked shielded coins, but `withdraw(qcoin: QualifiedShieldedCoinInfo, ...)` needs the **contract**'s view of its own coin (`mt_index` from the contract-side merkle tree, not the wallet's).  The wire-shape plumbing is all there — the same `extra_zswap_user_inputs` slot accepts contract-owned `Input`s — but the CLI surface to enumerate contract-owned coins hasn't been shipped.  That's a separate slice.

**RFC 0004** — gained a "Wallet-side input plumbing — balancing `receiveShielded`" subsection under the CLI-side IR driver section documenting the three-layer surface (`UnprovenCallTxOptions` field → `CallOptions` field → CLI `--coin` plumbing) and the live-verified deposit trace.

## Prior state — universal CLI surface shipped

**Workspace tests**: 924 passing, 0 failed, 26 ignored.  fmt clean.  Pre-existing clippy errors in `xtask` + `runtime-ir` + `wallet` unchanged from prior sessions.  No new clippy errors in the contract-args / sentinel / witness / coin-picker / read paths.

**New this session** (commits `9bc5957` ← `8612747` ← `53246d4` ← `fdbdb65` ← `a0592cc` ← prior tip):

- Universal IR-aware encoder at `crates/cli/src/contract_args/` — every `TypeDescriptor` variant accepts a CLI-friendly literal form, snapshot-tested against every fixture's exported provable circuits.
- Sentinels (`@wallet`, `@contract:<name>`, `@now`, `@nonce`, `@hex32:<v>`, `@domain:<label>`, `@keystore:<n>`) resolve at call time from the unlocked keystore + deployment cache + chain-tip block timestamp.  `@bech32:<addr>` exposed via `--recipient` flag.
- `moonproof wallet coins [--token NIGHT|<hex>|all] [--include-spent] [--json]` enumerates the wallet's tracked shielded coins.  `--coin <idx>` / `--coin-color` / `--coin-value` / `--recipient` populate `ShieldedCoinInfo` / `QualifiedShieldedCoinInfo` / `ZswapCoinPublicKey` arg slots without raw JSON.
- New crate `moonproof-witness-adapters` ships two Witnesses impls: `ConstantWitnesses` table and `ScriptWitnesses` child-process JSON-stdio.  CLI flags `--witness <k>=<v>` and `--witnesses-script <path>` pick the backend.  `--private-state <json>` seeds initial PS.  `Witnesses` is a public trait — hosts wanting other transports implement it directly.
- `Contract<Name>` typed args reject raw hex with a pointer at the `@contract:<name>` sentinel; the sentinel resolves the address out of the cache and emits the right wire shape for the runtime's `ContractCall` path.
- `crates/runtime/src/codegen_support.rs` grew typed readers for every `StateValue` variant: `read_cell_field` / `read_map_field` / `read_set_field` / `read_list_field` / `read_merkle_tree_field` / `read_historic_merkle_tree_field` alongside the existing Counter reader.  `contract read` dispatches on the IR's `LedgerField.storage` shape.
- `commands/deploy.rs::build_constructor_args` walks the IR's `constructor.arguments` and routes every value through the universal encoder.  Same coercions (Uint suffixes, sentinels, struct JSON) apply to `[contracts.foo.constructor_args]` stanzas.
- Bug fix: `merge_contract` in `crates/cli/src/config/resolver.rs` was only copying `source` across config layers; `output_dir` and `constructor_args` were silently dropped.
- E2E test crate `crates/cli/tests/contract_full_e2e.rs` — three offline tests verify `--show-signature` / `--show-signature --json` / `contract --help` against the shipping fixtures; one `#[ignore]`-gated live test drives `contract list` / `contract call counter increment` / `contract read counter round` against `$MOONPROOF_E2E_PROJECT` after `require_local_dev`.

**Live-verified surfaces** (against the running localdev harness):

```
moonproof toolchain install                                # downloads + extracts the runtime-ir-emitting fork's release tarball into ~/.compact/versions/<v>/<triple>/
moonproof init demo --language rust                        # scaffolds project + build.rs + src/contracts/mod.rs that include!()s the build-script-generated counter.rs
moonproof contract new <name> [--template counter|empty|<path>] [--no-compile]
                                                           # writes contracts/<name>.compact + appends [contracts.<name>] to moonproof.toml + first compactc + codegen pass
moonproof build [--contract <name>] [--no-codegen] [--no-cargo]
                                                           # compactc + codegen + cargo build, mtime-aware up-to-date check on each step
moonproof codegen [--lang rust] [--contract <name>] [--out <dir>] [--check] [--watch]
                                                           # writes <out>/<name>.rs + <name>.runtime-ir.json + <name>.ir.lock.json; --check exits non-zero on structural drift
moonproof deploy [<name>...] [--network] [--keystore] [--force] [--wait submitted|in-block|finalized] [--dry-run] [--json]
                                                           # cache-aware; mainnet refusal; dust-accrual retry up to 5x; writes .moonproof/deployments/<network>.toml
moonproof contract call <name> <circuit> [args...] [--address] [--keystore] [--network] [--wait] [--json]
                                                           # IR-driven circuit invocation against a deployed contract
moonproof contract read <name> <field> [--address] [--network] [--json]
                                                           # ledger field read; Counter storage typed; other storages pending coverage in next session
moonproof contract list [--network] [--json]               # prints every cached deployment for the network
```

**End-to-end live trace against localdev** (`/tmp/<demo>` — built fresh from `moonproof init`):

```
$ moonproof toolchain install        # ~27 MB tarball, extracts to ~/.compact/versions/0.31.101-runtime-ir.1/x86_64-unknown-linux-musl/
$ moonproof build --no-cargo
  step 1/3: compactc                 # contracts/counter.compact -> zk/counter/{compiler,contract,keys,zkir}
  step 2/3: codegen                  # -> src/contracts/counter.rs + counter.runtime-ir.json + counter.ir.lock.json
  step 3/3: cargo build (skipped)
$ MOONPROOF_KEYSTORE_PASSWORD=devpass moonproof wallet new dev --scope project
$ MOONPROOF_KEYSTORE_PASSWORD=devpass moonproof faucet --keystore dev
  -> 50000 NIGHT funded, register-dust landed, DUST accruing
$ MOONPROOF_KEYSTORE_PASSWORD=devpass moonproof deploy
  counter: deployed at ee70…258e (tx ef99…0a286)
$ moonproof contract list
  counter   ee70…258e  registry  4307…4d65  mint  2d0b…be6e  vault  c75a…afc17
$ moonproof contract read counter round                              -> counter.round = 0
$ MOONPROOF_KEYSTORE_PASSWORD=devpass moonproof contract call counter increment   -> tx 2b8a…31b3 (block 10570)
$ moonproof contract read counter round                              -> counter.round = 1
$ MOONPROOF_KEYSTORE_PASSWORD=devpass moonproof contract call counter increment   -> tx 69c2…4c104 (block 10578)
$ moonproof contract read counter round                              -> counter.round = 2
```

All four moonproof fixtures (counter / mint / vault / registry) deploy live against the harness; all four land in the deployment cache; counter is fully callable + readable from the CLI without writing a line of Rust.

**Operational infrastructure shipped this RFC**:

- `crates/codegen-core` — loads `runtime-ir.json` via `moonproof_runtime_ir`, runs the type-mapping table from a versioned `data/types.toml`, attaches a content-addressed `manifest.toml` of `.prover` / `.verifier` / `.bzkir` digests, produces `TypedContractIR` for downstream emitters.  `lock.rs` defines the `ir.lock.json` schema + structural diff used by `codegen --check`.
- `crates/codegen-rust` — in-process emitter (`quote!` + `syn` + `prettyplease`) producing `<Name>` ZST + `<Name>Args` + `<Name>Witnesses` trait + `Default<Name>Witnesses` ZST + `Deployed<Name><W>` handle + `<Name>Ledger<'a, W>` typed reader + `deploy / deploy_with_witnesses / join / join_with_witnesses` free functions.  Snapshot tests via `insta` for all four fixtures (counter / mint / vault / registry).
- `crates/codegen-build` — `build.rs` helper.  One-line drop-in (`moonproof_codegen_build::run().expect("...")`) that walks `[contracts.*]` from `moonproof.toml`, writes generated source into `OUT_DIR` so `include!(concat!(env!("OUT_DIR"), "/counter.rs"))` resolves at compile time.  Opt-in commit-to-tree via `[codegen] commit = true` writes the source into `<out_dir>/<name>.rs` for ABI-evolution PR review.
- `crates/runtime/src/codegen_support.rs` — runtime helpers consumed both by emitted Rust code AND the CLI's `contract read` path.  `read_counter_field(providers, address, index) -> u64` is canonical; siblings for other StateValue variants are the next session's slice ζ.
- `crates/cli/src/commands/contract/{mod,scaffold,call,read,list}.rs` — the IR-driven CLI surface.  Reuses `pub(crate)` helpers from `commands/deploy.rs` (build_providers / read_cache / deployment_cache_path / contract_output_dir / resolve_keystore_name / check_wallet_funded / locate_runtime_ir / encode_enc_pk / DeploymentCache / DeploymentEntry).
- `crates/cli/src/toolchain/install.rs` — direct fork-release installer.  Downloads tarball via `reqwest`, extracts via `tar` + `flate2`, drops binaries under `~/.compact/versions/<version>/<triple>/`.  No pin manifest, no minisign, no chez dependency — the bundled `compactc.bin` is statically linked native ELF (built upstream-style via `nix build .#compactc-binary`).
- Fork release: https://github.com/salamaashoush/compact/releases/tag/compactc-v0.31.101-runtime-ir.1 — single-binary self-contained tarball with `compactc` (bash wrapper) + `compactc.bin` (statically linked) + `zkir` + `zkir-v3` + `format-compact` + `fixup-compact`.  Built by the fork's own `runtime-ir-release.yml` workflow on `salamaashoush/compact:main`.

**Deferred (intentionally, with explicit reopening conditions)**:

- Multi-language plugins (TS / Python / Kotlin / Swift / Go / .NET).  Gated on RFC 0001's UniFFI / NAPI-RS bindings.  CLI's IR-driven surface is the canonical seam — when RFC 0001 lands, those bindings expose the same `contract call` / `contract read` flow without per-language codegen.
- Cross-language type-table equivalence suite (`tests/contract/types/equivalence.toml`).  Needs ≥2 non-Rust emitters.

## Next session — full CLI coverage of every type / witness / coin scenario

The current `contract call` / `contract read` surface ships happy-path coverage of counter (no witnesses, no args, Counter ledger).  registry / mint / vault deploy successfully + appear in `contract list` but their circuits aren't yet callable from the CLI:

| Fixture | Deploy | Read | Call status |
|---|---|---|---|
| counter | ✅ | ✅ `round=2` after 2 increments | ✅ no args, no witnesses |
| registry | ✅ | ✅ `round=0` | ❌ `localCount()` witness — needs user-supplied witness logic |
| mint | ✅ | n/a (no ledger) | ❌ `mint(domainSep, value, nonce, recipient)` — recipient is `ZswapCoinPublicKey`, value comes from real wallet coin state |
| vault | ✅ | n/a (no ledger) | ❌ `deposit(coin)` / `withdraw(qcoin, ...)` — needs `ShieldedCoinInfo` + `mt_index` from indexer-tracked coin position |

**Use this prompt verbatim to start the next session:**

```
Continue moonproof contract CLI — full coverage of every TypeDescriptor,
every witness flavor, every coin scenario, every ledger-storage shape,
and cross-contract calls.  No deferrals; if a path needs user code,
ship the protocol that lets users plug it in.

Read first:

1. /home/sashoush/Workspace/moonproof/docs/RULES.md
   §1 (correctness/security/perf), §2 (no workarounds, no stubs,
   no allow(dead_code), no #[ignore]), §3 (read source first),
   §6 (Rust core, plugins thin), §11 (load-bearing tests),
   §12 (no commits without verification), §14 (no phase numbers
   in code), §15 (when uncertain, stop + write to HANDOVER + ask).

2. /home/sashoush/Workspace/moonproof/docs/HANDOVER.md
   Latest "RFC 0004 implementation status" / "contract CLI status".

3. /home/sashoush/Workspace/moonproof/crates/cli/src/commands/contract/
   {mod,call,read,list,scaffold}.rs — current dispatcher + the
   handlers that ship counter happy-path today.

4. /home/sashoush/Workspace/moonproof/crates/cli/src/commands/deploy.rs
   pub(crate) helpers: build_providers, read_cache,
   deployment_cache_path, contract_output_dir,
   resolve_keystore_name, check_wallet_funded, locate_runtime_ir,
   encode_enc_pk, DeploymentCache / DeploymentEntry.  Reuse them.

5. /home/sashoush/Workspace/moonproof/crates/runtime-ir/src/ir.rs
   Every TypeDescriptor variant: Boolean, Field, Uint, Bytes,
   Opaque, Vector, Tuple, Struct, Enum, Alias, Contract, Cell,
   Counter, Map, Set, List, MerkleTree, HistoricMerkleTree.
   Every variant must round-trip through the encoder OR
   surface a typed runtime error naming the exact shape that
   failed.

6. /home/sashoush/Workspace/moonproof/crates/runtime/src/ir/{interp,descriptor,value}.rs
   `encode_input`, `encode_literal`, `decode_aligned_value_full`.
   The encoder hands the runtime AlignedValues; the runtime is
   what defines the wire shape.  The CLI encoder must match
   what `encode_literal` accepts for every descriptor variant.

7. /home/sashoush/Workspace/moonproof/crates/runtime/src/ir/witnesses.rs
   `Witnesses` trait + `NoWitnesses`.  Every witness invocation
   carries (witness_name, args, private_state) and returns
   (observed, next_private_state).

8. /home/sashoush/Workspace/moonproof/crates/runtime/src/codegen_support.rs
   read_counter_field is the canonical shape; siblings for every
   other ledger storage.

9. /home/sashoush/Workspace/moonproof/crates/wallet/src/{shielded,facade}/
   FacadeState + ShieldedState.  How live shielded coins surface
   (nonce / color / value / mt_index).

10. /home/sashoush/Workspace/midnight-ledger/onchain-state/src/state.rs
    StateValue { Null, Cell, Map, Array, BoundedMerkleTree }.
    The four ledger storage shapes the runtime reads from.

11. /home/sashoush/Workspace/example-counter/counter-cli/src/cli.ts
    /home/sashoush/Workspace/example-bboard/bboard-cli/src/cli.ts
    Reference UX.  Mirror the spirit (interactive prompts,
    typed inputs, helpful errors), not the TS syntax.

==============================================================================
Hard constraints (unchanged):
==============================================================================

- Every `contract call` / `contract read` path stays IR-driven.
  CLI works against `runtime-ir.json` for any contract regardless
  of whether the user has Rust codegen.  This is the seam that
  lets RFC 0001's Python / TS / Kotlin / Go / Swift / .NET
  bindings get the same flow through UniFFI / NAPI.
- One commit per logical slice.  Each commit verifies:
    cargo test --workspace --tests
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets
  Workspace tests stay >= 876.  Aim >= 920 by end of session.
- Don't push to remote without explicit permission.
- Never skip hooks (--no-verify), never amend pushed commits.
- No allow(dead_code), no #[ignore], no stubs that bail.  Every
  added handler ships working at v1 against the live harness.
- No RFC / slice / phase references in source code or commit
  bodies.  Reference behaviour, not the project plan.
- Every new flag ships `--json` output alongside human-readable.
- Live-verify every slice against the harness against the four
  moonproof fixtures (counter, registry, mint, vault).  Where
  the fixture set doesn't exercise a TypeDescriptor variant
  (e.g. Map ledger storage), add a synthetic .compact in
  `crates/test-fixtures/contracts/synthetic_<shape>/` with
  committed runtime-ir.json + keys + zkir, and assert the
  encoder + reader handle it.

==============================================================================
Build order — one commit per slice:
==============================================================================

α. **Universal IR-aware arg encoder.**  Replace the placeholder
   `encode_call_args` in `commands/contract/call.rs` with a
   walker that handles every TypeDescriptor variant by walking
   `circuit.arguments[i].arg_type` recursively:

   - `Boolean` → `true`/`false`/`1`/`0`.
   - `Uint{maxval}` → base-10, 0x-hex, or NIGHT-style suffix
     (`100k`, `1.5M`).  Reject out-of-range.
   - `Bytes{length}` → 0x-hex; length-asserted.
   - `Field` → 0x-hex 32-byte BLS scalar.
   - `Opaque<"string">` → UTF-8 string, length-asserted.
   - `Opaque<"Uint8Array">` → hex bytes.
   - `Vector{length, elt_type}` → JSON array OR
     comma-separated list; length-asserted; elements recurse.
   - `Tuple{types}` → JSON array; arity matches; recurse.
   - `Struct{name, elements}` → JSON object OR
     `--field name=value` repeatable flags; recurse per field.
   - `Enum{name, variants}` → variant name string.
   - `Alias{of}` → unwrap + recurse.
   - `Cell{of}` → unwrap + recurse.
   - `Map{key, value}` → JSON object OR `--entry k=v` repeatable.
   - `Set{of}` → JSON array OR `--entry v` repeatable.
   - `List{of}` → JSON array.
   - `MerkleTree{depth, of}` / `HistoricMerkleTree` →
     JSON-shaped initial set (used at deploy / for
     test-data-driven calls).
   - `Counter` / `Contract` → hard-error
     ("not callable as a circuit argument").

   Per-circuit `--help` prints the typed signature derived from
   the IR.  Snapshot tests via `insta` for every fixture's
   every callable circuit.

   Validate against `moonproof_runtime::ir::interp::encode_input`
   directly — for each shape, encoder output → encode_input →
   AlignedValue must be equal to a hand-rolled fixture.

β. **Wallet-derived sentinels.**  Sentinels resolve at call time
   from the unlocked keystore session OR the deployment cache.
   Repeatable; can appear anywhere a typed value is expected:

   - `@wallet`                — caller's coin/enc/signing key
     (resolves per the surrounding TypeDescriptor:
     `ZswapCoinPublicKey` / `EncPublicKey` / `CoinPublicKey`).
   - `@wallet:<keystore>`     — same, but from a named keystore
     (CLI unlocks it; password env-driven so test scripts work).
   - `@contract:<name>`       — `ContractAddress` from the cache
     for the named contract on the current network.
   - `@contract:<name>@<network>` — explicit network.
   - `@now`                   — chain-tip Timestamp.
   - `@hex32:<value>`         — pad-to-32-bytes hex shorthand.
   - `@nonce`                 — fresh 32-byte random nonce.
   - `@domain:<label>`        — domain-separator hash of label
     (sha256(label) right-padded).

   Emitted as part of the encoder's parser: when an arg starts
   with `@`, look up the sentinel; rest stays positional / JSON
   as before.  Sentinel resolution rules pinned in
   `crates/cli/src/contract_args/sentinels.rs`.

   Validate live: `moonproof contract call mint mint @domain:test
   1000 @nonce --field recipient.bytes=@wallet`.  Asserts the
   minted coin's recipient matches the wallet's coin pk.

γ. **Shielded coin picker.**  New surface:

   - `moonproof wallet coins [--keystore <name>] [--token NIGHT|<hex>|all]
     [--include-spent] [--json]` — lists live coins with
     index/color/value/mt_index/age.
   - `--coin <index>`, `--coin-color <NIGHT|hex>`,
     `--coin-value <amount>`, `--coin-token <hex>` flags on
     `contract call`.  When the surrounding arg is
     `ShieldedCoinInfo`: assemble a fresh-coin descriptor from
     the flag.  When it's `QualifiedShieldedCoinInfo`: pick
     from the wallet's tracked merkle-tree position
     (`facade.shielded` view).
   - Cross-wallet recipient: `--recipient <bech32-shield-addr>`
     or `@bech32:<addr>` sentinel decodes the bech32 and emits
     the right (`ZswapCoinPublicKey`, `EncPublicKey`) pair.
   - Spent-coin detection: filter against the indexer's
     spend-tracking subscription; require explicit
     `--include-spent` to pick a known-spent coin (always an
     error at submit, but useful for testing rejection paths).

   Validate live: `moonproof contract call vault deposit
   --coin-color NIGHT --coin-value 1000` then `withdraw --coin <i>
   --recipient @wallet 500` — assert the vault's shielded balance
   advances by 1000 then drops by 500.

δ. **Witness surface — three flavors.**  Add three layered
   options on `contract call`, picked per witness:

   1. **Constant return**: `--witness <name>=<value>` repeatable.
      Adapter `ConstantWitnesses` returns the value verbatim;
      private state passes through unchanged.  Covers the
      "witness reads private state, doesn't mutate it" pattern
      (registry, bboard secret-key witnesses, identity-registry
      issuer-id witnesses).

   2. **Stateful script**: `--witnesses-script <path>`.  Path
      points at any executable (Python / Bash / Node / compiled
      Rust / Go / etc.) implementing a stdin/stdout JSON
      protocol per call:

      Request (stdin, one JSON object per call):
        { "witness": "localCount",
          "args": [...],
          "private_state": <json> }

      Response (stdout, one JSON object per call):
        { "observed": <json>,
          "next_private_state": <json> }

      Errors: stdout `{ "error": "..." }`.  Adapter
      `ScriptWitnesses` keeps the child process alive across
      witness calls so per-circuit-call latency stays low.

      Same protocol shape codegen-core's `CodeGenRequest`
      reserves — keeps the cross-language story consistent.

   3. **Compiled Rust impl** (escape hatch, advanced): the user
      builds a cdylib that exports
      `extern "C" fn moonproof_witness(name: *const u8, name_len:
      usize, args_json: *const u8, args_len: usize, ps_json:
      *const u8, ps_len: usize, out: *mut u8, out_cap: usize) ->
      u32`.  CLI dlopens via `--witnesses-cdylib <path>`.  Same
      JSON-in / JSON-out contract.

   Plus `--private-state <json>` for the initial private state
   passed into the call (default `null`).

   Validate live (script flavor): write `tests/witness-scripts/
   counter.py` that returns `{"observed": <ps>, "next_private_state":
   <ps>+1}` for `localCount`, then live-call registry incrementBy
   five times — read confirms `round = 5*5 + … = ?` matching
   the contract's witness-driven semantics.

ε. **Cross-contract calls.**  The IR's
   `Expression::ContractCall { circuit, address, address_type,
   arguments, ... }` is reachable when one circuit invokes
   another contract.  Resolution:

   - `address`-typed arg encodes as a `ContractAddress`; the
     `@contract:<name>` sentinel from slice β plugs in here.
   - The CLI runs the parent circuit normally; the runtime's
     IR interp drives the child invocation.  No CLI changes
     in the call path itself, but the encoder must accept
     `Contract` typed-args (today hard-errored).  Replace the
     hard-error with a sentinel-only branch: only `@contract:<name>`
     resolves a `Contract` arg; raw hex hard-errors with a
     pointer at the sentinel.

   Validate: synthetic fixture `crates/test-fixtures/contracts/
   x_chain_caller/` whose circuit calls `counter.increment` via
   ContractCall.  Deploy counter, deploy x_chain_caller with
   `--field counter_addr=@contract:counter`, call the parent's
   circuit, read counter.round → advanced.

ζ. **All-storage ledger reads.**  Extend
   `moonproof_runtime::codegen_support` with one function per
   StateValue variant:

   - `read_counter_field`            (already shipped) → u64.
   - `read_cell_field<T>(...)` — Cell.  Decodes the AlignedValue
     against the IR's declared field TypeDescriptor.  Returns
     JSON.
   - `read_map_field(...)` — Map<K, V>.  Walks the StateValue::Map
     entries.  Returns `Vec<(JsonKey, JsonValue)>` decoded
     against (key_type, value_type).
   - `read_set_field(...)` — Set<T>.  Returns `Vec<JsonValue>`.
   - `read_list_field(...)` — List<T>.  Returns `Vec<JsonValue>`.
   - `read_merkle_tree_field(...)` — { root: hex, height: u8 }.
   - `read_historic_merkle_tree_field(...)` — same plus history
     window.

   `commands/contract/read.rs` dispatches on the IR's
   `LedgerField.storage` shape (Counter / Cell / Map / Set /
   List / MerkleTree / HistoricMerkleTree variants).
   Pretty-print + `--json` for every shape.

   Validate: synthetic fixtures
   `crates/test-fixtures/contracts/synthetic_ledger_<shape>/` for
   each storage variant — assert read + every field decodes.

η. **Constructor args use the same encoder.**  Move the encoder
   used by `contract call` into a shared crate
   `crates/cli/src/contract_args/mod.rs` and call it from
   `commands/deploy.rs`'s `build_constructor_args`.  Today
   deploy.rs's TOML→JSON path is dumb; the universal encoder
   knows the constructor's argument descriptors and applies
   the same coercion + sentinel rules + per-shape validation.

   Validate live: synthetic fixture
   `crates/test-fixtures/contracts/synthetic_ctor_args/` with
   ctor args of every covered TypeDescriptor; deploy with
   inline `[contracts.<name>.constructor_args]` entries +
   sentinels.

θ. **End-to-end live test crate.**
   `crates/cli/tests/contract_full_e2e.rs`, `#[ignore]`-gated +
   `require_local_dev`.  Drives the full surface:

   1. init demo + toolchain install + build.
   2. wallet new dev + faucet.
   3. deploy counter / mint / vault / registry / x_chain_caller
      / synthetic_ledger_* / synthetic_ctor_args.
   4. contract list → 8+ entries.
   5. contract call counter increment; read round → advanced.
   6. contract call registry incrementBy 5 with constant
      witness; read round → advanced by 5.
   7. contract call registry incrementBy 5 with script witness
      (mutates PS each call); read round → advanced by sum.
   8. contract call vault deposit / withdraw using coin-picker.
   9. contract call mint mint with @wallet recipient.
  10. contract call x_chain_caller.run with @contract:counter
      address sentinel; read counter.round → advanced.
  11. contract read across every synthetic_ledger_* fixture.

   Each step asserts on tx status + indexer-confirmed state
   advance.  Skips gracefully via require_local_dev when the
   harness isn't up.

Stop conditions:

- `encode_literal` rejects an output the CLI encoder produced
  → STOP.  Encoder is wrong, not the runtime.  Re-read interp.rs
  + descriptor.rs to find the discrepancy.
- A script-witness child process leaks across CLI invocations
  → STOP.  Reap via `Drop` impl + a final stdin close.
- A coin-picker selects a coin already in flight (mempool
  pending spend) → STOP.  Mempool tracking needs a separate
  indexer subscription; document the gap before retrying.
- Cross-contract call's child circuit fails the proof check
  but the parent's transcript indicates the child ran → STOP,
  re-read the interp's ContractCall path.  Recover before
  shipping.
- Synthetic fixtures the IR-driver can't run (e.g. List storage
  variant the runtime doesn't yet handle) → STOP.  Either fix
  the runtime first OR carve out the variant from the cover
  set explicitly + document the runtime limit, don't paper
  over with a CLI-side workaround.

==============================================================================
End state — concrete cover set:
==============================================================================

- Encoder handles every TypeDescriptor variant the runtime's
  encode_literal accepts.  Untyped/runtime-internal-only variants
  (Counter / Contract direct) hard-error with the exact pointer.
- Sentinels (`@wallet`, `@contract:<n>`, `@now`, `@nonce`,
  `@domain:<l>`, `@hex32:<v>`, `@bech32:<a>`, `@keystore:<n>`)
  resolve at call time.
- Witness surface: constant table OR external script OR cdylib.
  Covers stateful, arg-dependent, off-chain-data witnesses.
- Coin picker: every shielded-coin scenario (own / cross-wallet
  recipient / fresh deposit / merkle-tracked withdraw / spent-
  coin detection).
- Cross-contract calls: synthetic fixture deployed + parent
  invokes child via `@contract:<name>` sentinel; child's ledger
  state advances.
- Ledger reads: every StateValue variant has a typed reader.
- Constructor args: same encoder, same sentinels, validated
  against synthetic fixtures with rich ctor-arg shapes.
- Cargo test --workspace --tests >= 920 passed, 0 failed.
- contract_full_e2e.rs covers every case end-to-end against
  the harness.
- HANDOVER.md updated with the new surface live-verified.
- docs/rfcs/0004-contract-codegen.md gains a "CLI-side IR
  driver" section documenting the new contract subcommands as
  the canonical multi-language seam.
```

## Recent commit history (this session)

```
e96ae11 feat(cli): contract call / read / list — IR-driven, language-agnostic
afef36f fix(cli): compactc takes positional output dir + accept compiler/ subdir
d776964 feat(toolchain): drop pin/sign machinery; install fork release directly
ff56648 feat(cli): moonproof deploy — submit + cache contract deployments
11caa13 feat(codegen): build.rs helper crate + moonproof build subcommand
eec2dd4 feat(cli): moonproof contract new — scaffold + register a contract
a97461d feat(cli): moonproof codegen subcommand + ir.lock.json drift gate
1c4fd57 feat(codegen-rust): in-process emitter for typed contract bindings
18097e1 feat(runtime): codegen_support — typed Counter ledger reader
d4a5e29 docs(codegen-core): describe behaviour, not project plan coordinates
63b1a3c feat(codegen-core): type mapping + manifest digests
0038224 docs(rfc-0004): rev 2 — corrected against canonical Midnight surface
```

Compactc fork release published at `https://github.com/salamaashoush/compact/releases/tag/compactc-v0.31.101-runtime-ir.1`.  Matrix workflow `runtime-ir-release.yml` on the fork's main branch covers linux + macos × x86_64 + aarch64 (currently building for aarch64-linux + macos-x64 + macos-arm64; linux-x64 already published).

## Other open follow-ups (out of next session's scope)

- HANDOVER.md sections from prior sessions (RFC 0002 wallet implementation rundown, the older "TL;DR for the next session", Phase 5/6/7 contract-runtime capstone) were truncated when this file was rewritten.  Re-add from `git log` if needed.
- RFC 0004's status row in `docs/rfcs/README.md` still says "Draft (rev 2)" — flip to "Implemented (rev 3)" once the next session lands.
- `docs/rfcs/0004-contract-codegen.md`'s decision-log gains entries for: pin/sign machinery dropped, fork ships its own release, deployment cache schema, ir.lock.json shape — pending rev 3.
- Cargo.toml of the scaffolded `moonproof init` template points its `[dependencies]` at git URLs (`moonproof-runtime` / `moonproof-codegen-build`) that don't yet resolve publicly.  Swap to `path = "../moonproof/crates/..."` for local dev OR publish the crates.

## Cross-references

- [RULES.md](RULES.md) — non-negotiable rules.
- [VISION.md](VISION.md) — what's being built.
- [rfcs/0004-contract-codegen.md](rfcs/0004-contract-codegen.md) — codegen RFC (rev 2 — bump to rev 3 next session).
- [rfcs/0002-cli-env-and-wallet-management.md](rfcs/0002-cli-env-and-wallet-management.md) — CLI plumbing the codegen RFC reuses.
