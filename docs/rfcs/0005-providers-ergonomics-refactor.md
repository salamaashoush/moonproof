# RFC 0005 — Providers ergonomics refactor

| Status | Draft |
|---|---|
| Author | (pending) |
| Created | 2026-05-01 |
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
