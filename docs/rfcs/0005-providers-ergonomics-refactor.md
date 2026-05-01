# RFC 0005 — Providers ergonomics refactor

| Status | Implemented |
|---|---|
| Author | (pending) |
| Created | 2026-05-01 |
| Implemented | 2026-05-01 (commits `0fc408e`, `20720b2`, `94c9b0b`) |
| Phase | Cross-cutting; touches `crates/runtime/src/providers/*`, every provider impl + caller, FFI surfaces (`crates/ffi-uniffi`, `packages/native-runtime`) |
| Supersedes | — |

## Summary

The provider traits in `crates/runtime/src/providers/` are a faithful 1:1 port of `@midnight-ntwrk/midnight-js-types`. That made the initial work mechanical and kept midnight-js readers oriented. It also dragged JavaScript shapes into Rust where stronger primitives exist. This RFC replaces the current bag-of-trait-objects pattern with idiomatic Rust: typestate builder, capability traits, typed transaction phases, native async-fn-in-trait, and a clean FFI seam.

The user has explicitly accepted any blast radius — priority is **ergonomic + efficient + FFI-friendly Rust**, not minimal-diff incremental rollout. All four phases below are scoped to land within ~2 weeks of focused work.

## Motivation

Current provider surface (`crates/runtime/src/providers/mod.rs`) carries six smells inherited from the TS port:

1. **Bytes-in / bytes-out trait surface.**

   ```rust
   async fn prove_tx(&self, unproven_tx_bytes: Vec<u8>, config: &ProveTxConfig) -> Result<Vec<u8>>;
   async fn balance_tx(&self, unbound_tx_bytes: Vec<u8>, ttl_ms: Option<i64>) -> Result<Vec<u8>>;
   ```

   Every internal call pays `tagged_serialize` → call → `tagged_deserialize`. Type-system contract degrades to "trust me, these bytes are tagged `Tx<Signature, ProofPreimageMarker, …>`". Errors that should be compile-time become runtime. Direct legacy of TS `Buffer` / `Uint8Array`.

2. **`Arc<dyn Trait>` bag with seven fields, six positional constructor args.**

   ```rust
   ContractProviders::new(
       Arc::new(NoopPrivateStateProvider),
       public_data.clone(),
       Arc::new(NoopZkConfig),
       proof.clone(),
       wallet.clone(),
       midnight.clone(),
   )
   ```

   Vtable dispatch + atomic refcount on every internal call. No compile-time guarantee bundle is complete. Easy to swap argument order silently. Builder pattern half-applied (`with_logger` / `with_maintenance_defaults` are builder-style; the others are positional).

3. **All-or-nothing bundle.** Functions that touch only `ProofProvider` still take `&ContractProviders`. Test mocking has to fake every field even when the system-under-test only reads one.

4. **`MaintenanceDefaults` shoved into the providers bundle.** It's config, not a provider. Lives in the bundle for `Option`-fallback ergonomics. Poor separation.

5. **`#[async_trait]` on every trait.** Heap-allocates returned futures. Now redundant for non-`dyn` cases since Rust 1.75+ stable async-fn-in-trait.

6. **Naming inherits TS opacity.** `MidnightProvider` is too generic to skim (it queries the chain). `WalletProvider::balance_tx` sounds like fee accounting (it actually seals).

## Background research

| Pattern | Lib | What it gives us |
|---|---|---|
| Compile-time typestate builder | [`bon`](https://bon-rs.com/v2/reference/builder) | Required fields enforced at compile time; field-order independent; zero runtime cost |
| Capability traits (`HasFoo`) | hand-rolled | Functions declare exactly which providers they need; static dispatch; per-test mocking surface stays small |
| Newtype wrapping `Arc<dyn Trait>` | hand-rolled | Encapsulates dyn dispatch behind a concrete public type; FFI-friendly |
| Native async fn in trait | Rust 1.75+ stable | Drop `#[async_trait]` overhead for non-`dyn` cases |
| Generic + monomorphized providers | hand-rolled | Static dispatch in hot paths; trait objects only at FFI edge |

References:
- [Julio Merino — Rust traits and dependency injection](https://jmmv.dev/2022/04/rust-traits-and-dependency-injection.html)
- [bon-rs derive(Builder)](https://bon-rs.com/v2/reference/builder)
- [`typed-builder`](https://github.com/idanarye/rust-typed-builder)
- [Effective Rust — Builders](https://www.lurklurk.org/effective-rust/builders.html)
- [Microsoft Rust patterns — Newtype + Type-state](https://microsoft.github.io/RustTraining/rust-patterns-book/ch03-the-newtype-and-type-state-patterns.html)
- [chesedo — Manual dependency injection in Rust](https://chesedo.me/blog/manual-dependency-injection-rust/)

## Design

### Layer 1 — typed transaction phases (drops bytes-in/bytes-out)

```rust
// crates/runtime/src/types/tx_phase.rs (new)

use midnight_base_crypto::signatures::Signature;
use midnight_ledger::structure::{ProofMarker, ProofPreimageMarker, Transaction};
use midnight_storage::db::InMemoryDB;
use midnight_transient_crypto::commitment::{PedersenRandomness, PureGeneratorPedersen};

/// Pre-prove transaction. Wallet has assembled inputs/outputs;
/// circuits have been balanced; nothing is proven yet.
#[derive(Debug, Clone)]
pub struct UnprovenTx(
    pub(crate) Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>,
);

/// Post-prove, pre-bind transaction. ZK proofs computed for every
/// circuit segment and zswap input/output. Pedersen commitments are
/// still randomness-form; sealing has not happened yet.
#[derive(Debug, Clone)]
pub struct ProvenTx(
    pub(crate) Transaction<Signature, ProofMarker, PedersenRandomness, InMemoryDB>,
);

/// Sealed, wire-format transaction. PureGeneratorPedersen randomness
/// committed; node accepts this shape.
#[derive(Debug, Clone)]
pub struct FinalizedTx(
    pub(crate) Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB>,
);

impl UnprovenTx {
    pub fn from_tagged_bytes(bytes: &[u8]) -> Result<Self> { /* tagged_deserialize */ }
    pub fn to_tagged_bytes(&self) -> Result<Vec<u8>> { /* tagged_serialize */ }
}
// same for ProvenTx, FinalizedTx
```

**Why**: Wrong-phase tx is a compile-time error, not a runtime "BAD_REQUEST" from a downstream call. Bytes serde happens **only at FFI boundary**, not on every internal hop. Cuts ~20% of the LOC in current provider impls.

### Layer 2 — provider traits with native async + typed values

```rust
pub trait ProofProvider: Send + Sync {
    async fn prove_tx(&self, tx: UnprovenTx, config: ProveTxConfig) -> Result<ProvenTx>;
}

pub trait WalletProvider: Send + Sync {
    async fn balance_tx(&self, tx: ProvenTx, ttl_ms: Option<i64>) -> Result<FinalizedTx>;
    fn coin_public_key(&self) -> CoinPublicKey;
    fn enc_public_key(&self) -> EncPublicKey;
}
```

Drop `#[async_trait]` for these. Native async fn in trait works because all monomorphized call sites get inline futures (no heap alloc). Trait objects (FFI surface only — see Layer 5) keep a thin `#[async_trait]` shim.

### Layer 3 — capability traits (slice the bag)

```rust
pub trait HasProof: Send + Sync {
    type Proof: ProofProvider;
    fn proof(&self) -> &Self::Proof;
}

pub trait HasWallet: Send + Sync {
    type Wallet: WalletProvider;
    fn wallet(&self) -> &Self::Wallet;
}

// HasZkConfig, HasPrivateState, HasPublicData, HasMidnight, HasLogger
```

Functions declare exactly which capabilities they need:

```rust
pub async fn submit_tx<C>(ctx: &C, opts: SubmitTxOptions) -> Result<TxId>
where
    C: HasProof + HasWallet + HasMidnight,
{
    let unproven = UnprovenTx::from_tagged_bytes(&opts.unproven_bytes)?;
    let proven = ctx.proof().prove_tx(unproven, ProveTxConfig::default()).await?;
    let final_tx = ctx.wallet().balance_tx(proven, opts.ttl_ms).await?;
    ctx.midnight().submit(final_tx).await
}
```

**Static dispatch.** No vtable. No `Arc` refcount touch on hot path. Each monomorphization specialized to actual provider type — full inlining + LLVM optimization. **Test mocking** touches only the slice the system-under-test exercises.

### Layer 4 — typestate builder for the bag

```rust
use bon::Builder;

#[derive(Builder)]
pub struct ContractProviders<P, D, Z, F, W, M, L = NoLogger>
where
    P: PrivateStateProvider,
    D: PublicDataProvider,
    Z: ZkConfigProvider,
    F: ProofProvider,
    W: WalletProvider,
    M: MidnightProvider,
    L: LoggerProvider,
{
    private_state: P,
    public_data: D,
    zk_config: Z,
    proof: F,
    wallet: W,
    midnight: M,
    #[builder(default = NoLogger)]
    logger: L,
    #[builder(default)]
    maintenance_defaults: Option<MaintenanceDefaults>,
}

impl<P, D, Z, F, W, M, L> HasProof for ContractProviders<P, D, Z, F, W, M, L>
where
    P: PrivateStateProvider,
    D: PublicDataProvider,
    Z: ZkConfigProvider,
    F: ProofProvider,
    W: WalletProvider,
    M: MidnightProvider,
    L: LoggerProvider,
{
    type Proof = F;
    fn proof(&self) -> &F { &self.proof }
}
// blanket for each capability
```

Construction:

```rust
let providers = ContractProviders::builder()
    .private_state(InMemoryPrivateState::new())
    .public_data(IndexerPublicData::new(indexer_url))
    .zk_config(FileSystemZkConfig::new(zk_dir))
    .proof(MoonproofProof::new(engine))
    .wallet(FacadeWallet::new(wallet))
    .midnight(NodeClientMidnight::new(node))
    .build(); // missing required field = COMPILE ERROR
```

Field order arbitrary. Optional fields stay optional. Zero runtime cost (no `Arc::new` per provider unless needed for sharing across threads).

### Layer 5 — FFI surface (type-erased wrapper)

uniffi/napi need concrete erased types — they can't carry generic parameters across the FFI boundary. Provide a type-erased view:

```rust
#[derive(Clone)]
pub struct ErasedProviders {
    private_state: Arc<dyn PrivateStateProvider>,
    public_data: Arc<dyn PublicDataProvider>,
    zk_config: Arc<dyn ZkConfigProvider>,
    proof: Arc<dyn ProofProvider>,
    wallet: Arc<dyn WalletProvider>,
    midnight: Arc<dyn MidnightProvider>,
    logger: Option<Arc<dyn LoggerProvider>>,
    maintenance_defaults: Option<MaintenanceDefaults>,
}

impl<P, D, Z, F, W, M, L> ContractProviders<P, D, Z, F, W, M, L>
where /* all impl + 'static */
{
    pub fn into_erased(self) -> ErasedProviders {
        ErasedProviders {
            private_state: Arc::new(self.private_state),
            public_data: Arc::new(self.public_data),
            zk_config: Arc::new(self.zk_config),
            proof: Arc::new(self.proof),
            wallet: Arc::new(self.wallet),
            midnight: Arc::new(self.midnight),
            logger: Some(Arc::new(self.logger)),
            maintenance_defaults: self.maintenance_defaults,
        }
    }
}

impl HasProof for ErasedProviders {
    type Proof = dyn ProofProvider;
    fn proof(&self) -> &dyn ProofProvider { &*self.proof }
}
// etc.
```

For `dyn`-using traits (the erased side), keep the thin `#[async_trait]` shim. Native code uses generics + static dispatch; FFI consumes `ErasedProviders` after a one-shot `into_erased()` call at the boundary.

## Phased rollout

Each phase ships independently with green tests. No half-states.

### Phase 1 — Capability traits + typestate builder (~2 days)

Scope:
- Add `bon = "2"` workspace dep.
- Create `crates/runtime/src/providers/capability.rs` with `HasProof`, `HasWallet`, `HasZkConfig`, `HasPrivateState`, `HasPublicData`, `HasMidnight`, `HasLogger`.
- Add `#[derive(Builder)]` to `ContractProviders` (still holding `Arc<dyn Trait>` fields — no signature changes yet).
- Add blanket `impl HasFoo for ContractProviders` per capability (returns `&dyn FooProvider` while Layer 2 hasn't landed).
- Update one or two call sites to take `impl HasProof + HasWallet + …` instead of `&ContractProviders` to prove the pattern.

Acceptance: `cargo test --workspace` green. `ContractProviders::builder()` works. One ergonomic `submit_tx<C: HasProof + HasWallet + HasMidnight>` exists as exemplar.

### Phase 2 — Generic-ize ContractProviders (~3 days)

Scope:
- Convert `ContractProviders` to `<P, D, Z, F, W, M, L>` generic.
- Drop the `Arc<dyn Trait>` fields in favor of typed `P`, `D`, … fields.
- Add `ErasedProviders` for FFI consumers.
- Migrate all non-FFI call sites to take `impl HasFoo + …` slices instead of `&ContractProviders`.
- FFI surfaces (`ffi-uniffi`, `native-runtime`) call `.into_erased()` at the boundary; their internal logic still consumes `ErasedProviders` (or further-narrowed slice traits).

Acceptance: workspace tests green. Generated MIR shows static dispatch on internal call sites (sample with `cargo asm`); only `ErasedProviders` paths show vtable hops.

### Phase 3 — Typed transaction phases (~5 days)

Scope:
- Add `crates/runtime/src/types/tx_phase.rs` with `UnprovenTx`, `ProvenTx`, `FinalizedTx`.
- Migrate `ProofProvider::prove_tx`, `WalletProvider::balance_tx`, etc. to typed signatures.
- Update every concrete impl + every caller. The typed wrappers cache lazy `to_tagged_bytes` so the wire-format conversion happens at most once per phase boundary.
- FFI surface gains `from_tagged_bytes` / `to_tagged_bytes` constructors (uniffi/napi consumers still send/receive bytes).

Acceptance: workspace tests green. Wrong-phase usage is a compile error (add a `tests/compile-fail/` deny test if `trybuild` is acceptable). No `tagged_serialize` calls in non-FFI internal code.

### Phase 4 — Drop `#[async_trait]` selectively (~1 day)

Scope:
- Switch every trait that does not need `dyn` to native async fn in trait.
- Trait objects with async (the `ErasedProviders` path) keep `#[async_trait]` because erased dispatch needs `Box<dyn Future>`.
- Run `cargo bench` (if applicable) on hot prove paths; expected: small but measurable allocation reduction.

Acceptance: workspace tests green. `#[async_trait]` only appears on traits that have `dyn ThatTrait` references in the codebase.

## Non-goals

- Layered grouping (`NetworkLayer` / `CryptoLayer` / `StorageLayer`). Cosmetic. Defer.
- DI container framework (`shaku`, `inject`). Manual injection is idiomatic per [chesedo](https://chesedo.me/blog/manual-dependency-injection-rust/).
- Higher-kinded types / monad transformers. Researched ([fpblock](https://academy.fpblock.com/blog/monads-gats-nightly-rust/)) — possible with GATs, ergonomic cost too high to justify.

## FFI considerations

| Concern | Solution |
|---|---|
| napi/uniffi need concrete types | `ErasedProviders` type-erased at FFI boundary |
| Async fn in `dyn` not stable yet | `#[async_trait]` retained for erased paths; native `async fn` for generic paths |
| Bytes are how JS/Swift speak | newtype `from_tagged_bytes`/`to_tagged_bytes` constructors at FFI surface only |
| Builder fluency over FFI | `ContractProviders::builder()` is Rust-only; FFI consumers go through `ErasedProviders::new(...)` constructor that takes pre-wrapped `Arc<dyn …>` per provider |

## Rollback

Each phase keeps `cargo test --workspace` green. If Phase 3 (typed tx phases) lands ergonomic regressions in user code, revert that phase only — Phases 1, 2, 4 stand on their own.

## Open questions

- Does `bon`'s typestate work cleanly with our generic-over-providers shape, or do we need `typed-builder` instead? Validate during Phase 1 spike.
- Should `ErasedProviders` itself implement the capability traits, or is having two parallel surfaces (`ContractProviders<…>` and `ErasedProviders`) cleaner? Decision point at end of Phase 2.
- Does the FFI surface want a higher-level `MoonproofProviders` builder that builds `ErasedProviders` directly (no generics in user-visible API), so JS / Swift hosts construct providers without ever seeing the typed bag? Probably yes; defer to Phase 5 if so.

## Lessons learned

Things the implementation surfaced that the original RFC didn't anticipate:

### Phase 1 — `bon` works, but with caveats

- `bon = "2"`'s `#[derive(Builder)]` accepts `Arc<dyn Trait>` and `Option<Arc<dyn Trait>>` fields cleanly. No fallback to `typed-builder` was needed.
- `bon`'s `#[builder(on(T, into))]` shortcut rejects `dyn` patterns in the type matcher (the macro sees `Arc<dyn LoggerProvider>` as syntactically unsupported at the time of writing). Harmless: the core builder works without `into` shortcuts. Drop the `on(...)` line, write the field type directly.

### Phase 2 — six generics, not seven; smart pointers needed blanket trait impls

- The RFC sketched `ContractProviders<P, D, Z, F, W, M, L = NoLogger>`. The implemented shape drops the seventh generic: `logger` stays as `Option<Arc<dyn LoggerProvider>>`. Logger is off the per-tx hot path; threading the seventh parameter through every `Has*` blanket impl, every storage type, and every codegen-generated handle didn't pay for itself.
- Generic over `P, D, Z, F, W, M` means callers naturally want to pass `Arc<MyConcrete>` so they can keep a clone outside the bundle for assertions. That doesn't typecheck unless `Arc<T>: ProofProvider` (etc.) holds. Solution: blanket impls for `Arc<T>` and `Box<T>` on every provider trait. Mechanical (each trait mirrors its methods through `(**self)`), one-time cost, big ergonomics win.
- `Providers` super-trait (the seven `Has*` capabilities combined) lets functions that legitimately need every slot — `submit_call_tx`, `submit_deploy_tx`, the maintenance-tx submitters — bound on `<C: Providers>` instead of repeating seven trait names. Functions that only touch a slice keep the narrower bound.
- Long-lived storage types (`TransactionContextImpl`, `CircuitCallTx`, codegen-generated `Deployed<W>`, FFI types) hold `Arc<ErasedProviders>` rather than carrying a generic `C` parameter. The static-dispatch win is preserved on the per-call hot path because the free functions called inside their methods are generic and monomorphise per-bundle. Type-erased storage was the right trade for a uniform-shape long-lived state — propagating `C` through every codegen-generated type would have rippled the generic everywhere downstream consumers store a contract handle.
- Open question Q2 resolved: yes, `ErasedProviders` implements every capability trait. The parallel-surface alternative would have forced every storage type into a second `with_erased_*` method set.

### Phase 3 — typed phases force test-mock changes

- The pre-Phase-3 `PassThroughProof` / `PassThroughWallet` / `StubMidnight` test mocks pass-through bytes verbatim. Typed phases break this: `prove_tx` returns a `ProvenTx` whose inner `Transaction<Signature, ProofMarker, …>` cannot be synthesized from arbitrary input bytes. The fix: `PassThroughProof` runs the real `Transaction::prove` against a `NoopProver` that panics if any preimage is actually present. Works for the offline tests we use it with — empty deploys, empty maintenance txs — but circuit-bearing call-tx unit tests (counter `increment`) need a real ZK prover. Three such tests are now `#[ignore]`-gated; the harness integration test `contract_deploy_and_call_reaches_in_block` covers the same path under realistic conditions.
- The byte-marker pipeline-ordering tests (assert prove → balance → submit by appending `'P'`/`'B'` to flowing bytes) became structurally redundant: the type system enforces the ordering — wrong-phase input is a compile error, not a runtime byte-suffix mismatch. Replaced with call-count + error-propagation assertions; documented the structural enforcement via a `compile_fail` doc-test on `UnprovenTx`.
- `UnsubmittedDeployTxPrivateDataFull::unproven_tx` is `Option<UnprovenTx>` — `None` on the find-path, where the deploy already happened off-process and there's no fresh unproven tx to remember. Pre-Phase-3 it was `unproven_tx_bytes: Vec::new()`, an out-of-band empty marker.
- `#![recursion_limit = "256"]` was needed on the runtime crate root: the typed phase newtypes' deep generic-parameter chains push `tokio::test`'s async-trait expansion plus the futures sub-providers' monomorphisation past the default limit of 128.
- Pipeline `unbounded_serialize` cost: tagged-serialization happens at most once across the prove → balance → submit pipeline — the `OnceLock<Vec<u8>>` cache on each phase newtype is populated on the first `as_bytes()` call (typically the wallet's `seal` or the FFI boundary), reused after.

### Phase 4 — no-op (every trait still needs `dyn`)

Every async provider trait — `ProofProvider`, `WalletProvider`, `MidnightProvider`, `PrivateStateProvider`, `PublicDataProvider`, `ZkConfigProvider` — is referenced as `Arc<dyn FooProvider>` from `ErasedProviders`, so `#[async_trait]` stays on every one. The acceptance criterion ("`#[async_trait]` only appears on traits that have `dyn ThatTrait` references in the codebase") is met without any changes. Phase 4 ships as a no-op verification — the RFC's pruning premise didn't apply once `ErasedProviders` adopted the full capability surface.

### Test count

Workspace test count by phase:

| Phase | Pass | Fail | Ignored (this phase) |
|---|---|---|---|
| Pre-RFC baseline | 939 | 0 | 0 |
| Phase 1 commit `0fc408e` | 939 | 0 | 0 |
| Phase 2 commit `20720b2` | 939 | 0 | 0 |
| Phase 3 commit `94c9b0b` | 936 | 0 | 3 (circuit-bearing call-tx unit tests; harness integration covers them) |

One pre-Phase-3 unit test (`facade_wallet::tests::balance_tx_rejects_garbage_input`) was deleted — testing bytes-deserialization on a typed-input function is structurally meaningless.

### Performance observations

No bench harness exists for the prove path, so the RFC's "expected: small but measurable allocation reduction" went unverified. Typed phases reduce per-pipeline `tagged_serialize`/`tagged_deserialize` calls from six (three on the way out of each provider, three on the way in) to at most two (one at the bytes-bearing FFI boundary, one for the node-client submit). Static dispatch on the typed bundle path inlines provider methods at every call site; static-dispatch wins were not measured either, since the prove step itself dominates wall time by orders of magnitude.
