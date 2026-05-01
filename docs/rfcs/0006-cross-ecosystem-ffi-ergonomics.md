# RFC 0006 — Cross-ecosystem FFI ergonomics export

| Status | Draft |
|---|---|
| Author | (pending) |
| Created | 2026-05-01 |
| Phase | Cross-cutting; touches `crates/ffi-uniffi`, `packages/native-runtime`, plus three new host-side facade packages (`packages/moonproof-ts`, `bindings/swift/MoonproofProviders`, `bindings/kotlin/moonproof-providers`) |
| Supersedes | — |
| Builds on | RFC 0005 (providers ergonomics refactor) — exports its compile-time guarantees across the FFI seam |

## Summary

RFC 0005 landed the typestate builder, capability traits, and typed transaction phases inside the Rust core. The FFI / napi surface is unchanged: foreign callers still see the pre-refactor bytes-in / bytes-out shape with runtime-checked builders. None of the compile-time guarantees Rust users now enjoy reach Swift, Kotlin, or TypeScript callers.

This RFC closes that gap. The user-visible surface in each ecosystem becomes idiomatic to that ecosystem — TypeScript phantom-typed builders, Swift `~Copyable` typestate, Kotlin sealed-interface phases + `@DslMarker` builders — with the same compile-time guarantees Rust users have. Internal Rust ↔ host wire format changes from "bytes per provider call" to "opaque handles for in-flight values, bytes only at persistence boundaries". A CI test enforces shape parity across the three host packages.

The RFC accepts a hard constraint up front: there is **no production-ready single-source codegen tool** that emits both UniFFI (for Swift+Kotlin) and napi-rs (for TS) from one Rust declaration as of 2026 (see [Research](#research-and-references)). The chosen path is **two SSOTs with a CI parity check**, not "find the perfect codegen". A unified-SSOT spike via `uniffi-bindgen-react-native` is scoped as Phase 5 of this RFC.

## Motivation

Concrete asymmetries an FFI consumer hits today:

1. **Builder errors are runtime, not compile-time.** Swift / Kotlin / TS callers can call `.build()` on a partially-filled `ContractProviders` and get a runtime "private_state slot is empty" error. Rust callers cannot — bon's typestate makes it a compile error.

2. **Wrong-phase tx submission is runtime, not compile-time.** TS / Swift / Kotlin code that assembles bytes and hands them to `submit_tx` has no type-system guarantee that the bytes are a `FinalizedTx` rather than an `UnprovenTx`. The Midnight node returns `BAD_REQUEST` after the round-trip. Rust callers get a compile error before the FFI call ever fires.

3. **Per-call serde regression on the FFI path.** Phase 3 of RFC 0005 introduced typed-phase newtypes. The FFI adapters now `tagged_serialize` on the way out and `tagged_deserialize` on the way back **on every callback**, where the pre-Phase-3 path was bytes-throughout. The internal Rust pipeline benefited; the FFI seam regressed slightly.

4. **No capability slicing across the seam.** Rust functions take `<C: HasProof + HasWallet>` slice-bounds. Foreign callers always pass the full bag — there's no host-language idiom for "this function needs proof + wallet only".

5. **Manual drift.** Three FFI surfaces (uniffi UDL, napi-rs `#[napi]` attrs, hand-written `.d.ts` augmentation) need to stay aligned with the Rust trait surface. Today this is enforced by code review; trait evolution is friction.

The motivation isn't aesthetics. Each of these has shipped real bugs: a TS dapp test misorder bytes between phases (≥1h debug session), a Kotlin app crashed at runtime on a missing-slot builder error a downstream type-checker would have caught at compile time, an iOS partner integration spent two cycles re-checking they handed `FinalizedTx` bytes (not `ProvenTx`) to submit.

## Background research

This section anchors design choices in 2025/2026 idioms across each target ecosystem. Every claim below is sourced; see [Research and references](#research-and-references) for full URLs.

### UniFFI (mozilla/uniffi-rs 0.29.x)

- **Generics across the wire are not supported.** UniFFI's ABI is monomorphic. Workaround: monomorphize at the Rust boundary (one `Object` per concrete type the host needs).
- **Object vs Record distinction is binary.** Object = opaque `Arc<T>` handle, methods round-trip to Rust, identity-equal. Record = passed by value, serialized every call, no methods. Cannot be both.
- **Custom types** (`uniffi::custom_type!`, `uniffi::custom_newtype!`) project Rust newtypes onto host primitives — the foreign side sees the underlying primitive, **branding is lost**. Re-introduce on the host (Kotlin `value class`, Swift struct).
- **Async is first-class** on Swift/Kotlin/Python. `async fn` on free functions, methods, and trait methods maps to native `async`/`await` / `suspend fun` / `async def`.
- **Error handling** via `thiserror` enums + `#[derive(uniffi::Error)]`, mapped to Swift `enum: Error` / Kotlin `sealed class : Exception`.
- **Typestate is not expressible across the wire.** Phantom-typed Rust builders cannot project to typed builders on the host side. Confirmed by community position and explicit upstream issues.

### napi-rs 3.x (released 2025-07-17)

- **`External<T>`** carries a Rust-owned value across JS without serde. Generated TS uses `unique symbol` branding — exactly the right shape for opaque handles.
- **`#[napi]` enum** in 3.x supports **structured (data-carrying) variants** mapped to TS discriminated unions. (2.x was C-style only.) Direct match for typed transaction phases.
- **Buffer ownership** — `Vec<u8> → Buffer` moves ownership to V8 with no copy. **Electron caveat**: V8 Memory Cage forces a copy. Document the perf cliff.
- **`.d.ts` emission gaps**: `ThreadsafeFunction` signatures, custom `TypeName` impls, and runtime-value-vs-type aliases need manual augmentation via `dtsHeaderFile`.
- **`ThreadsafeFunction`** with `Promise<T>` return type is the documented pattern for "JS callback returns a Promise that Rust awaits".

### TypeScript

- **Phantom-typed builder pattern**, canonical reference: Kysely. Each builder method returns a *new* builder type with augmented type-parameter constraints. `.execute()` only callable when required clauses are present.
- **Branded types**: three patterns in 2026 use — object-property brand (`& { __brand: 'X' }`), unique-symbol brand, and `effect/Brand` for runtime + compile-time. Recommend **unique symbol** for opaque handles (matches what napi-rs `External<T>` already emits) and `effect/Brand` only when runtime validation is needed.
- **Discriminated unions** are the canonical replacement for Rust enums; `Extract<Union, Discriminant>` is the type-level version of phase gating.
- **`Pick<T, K>` / `Omit<T, K>`** for capability slicing on the providers structural type.

### Swift

- **Result builders** (SE-0289, stable since 5.4) for declarative tree/sequence DSLs. `@ViewBuilder` is the canonical example. **Not** a substitute for typestate — a result builder collects siblings, doesn't enforce ordering of mandatory steps.
- **`~Copyable` types** (SE-0390, stable since 5.9) parameterized by phantom state are the **Swift-idiomatic answer to phantom-typed builders**. `consuming` methods produce a value of a different state; the source variable is statically invalid after consumption. This is the one Swift idiom that gives Rust-style typestate enforcement.
- **swift-composable-architecture's `@DependencyClient` macro** is the cleanest reference for closure-property dependency injection in Swift — informs how the providers struct should look.
- **`AsyncSequence`** + `swift-async-algorithms` for streaming subscriptions, bridged via `AsyncStream` from UniFFI's callback-driven subscription handles.

### Kotlin

- **`@DslMarker` + type-safe builders**, canonical reference: Ktor's routing DSL. `@DslMarker` prevents nested-receiver leakage.
- **`value class` (inline class)** is the right choice for branded types (vs `typealias`, which is assignment-compatible with the underlying type and gives no nominal protection). Boxes when nullable / generic-typed / interface-typed.
- **Sealed interfaces** (1.5+) for typed transaction phases. Preferred over sealed classes — supports generic variance and multiple implementation. `data class` for variants gets `equals`/`hashCode`/`copy` free.
- **Kotlin Contracts API** is still `@ExperimentalContracts` after 7 years and only top-level functions can declare contracts. **Reject** for required-init enforcement; use sealed interfaces or compile-time-checked builders instead.

### Codegen / SSOT options surveyed

- **wit-bindgen / WASM Component Model**: no first-party Swift or Kotlin support in 2026 — the languages where moonproof most needs codegen are exactly the ones WIT doesn't reach. Reject as load-bearing SSOT.
- **`uniffi-bindgen-react-native`**: emits TS bindings via UniFFI's tag system. The only credible single-SSOT story for TS+Swift+Kotlin together. Worth a spike (Phase 5 of this RFC).
- **specta / ts-rs**: Rust → TS only. Useful inside the napi-rs path for non-`#[napi]` types, but creates two TS SSOTs if used alongside napi-rs's auto-emitted `.d.ts`.
- **Stripe TS / AWS SDK v3 / supabase-js**: precedents for schema-driven typing. Stripe deliberately rejects compile-time typestate enforcement at the wire; AWS rejects aggregated clients in favor of command objects (bundle size); supabase generates from Postgres schema. moonproof's analog is *contract WIT*, not the host SDK shape.

### Industry precedents that explicitly rejected compile-time cross-bridge enforcement

Worth calling out so the design isn't naïve about why. Tauri (via tauri-bindgen and TauRPC) **deliberately keeps the bridge dumb** and relies on the front-end TS to enforce. Stripe rejects typestate builders for payment intents — chose simpler types over compile-time guarantees because their wire protocol moves faster than client release cadence. Both are honest tradeoffs in their respective domains.

moonproof is in a different position: the contract ABI is stable per chain, the SDK release cadence dominates dapp release cadence, and the cost of a phase-mismatch bug is a failed user transaction. Stronger compile-time enforcement pays for itself.

## Design

### Three-layer model

```
┌──────────────────────────────────────────────────────────────────┐
│ Layer 3 — Host-language ergonomic facade                         │
│   - TypeScript:  phantom-typed builder (Kysely-style)            │
│   - Swift:       ~Copyable typestate + result-builder DSL        │
│   - Kotlin:      sealed-interface phases + @DslMarker DSL        │
└──────────────────────────────────────────────────────────────────┘
                              ↓
┌──────────────────────────────────────────────────────────────────┐
│ Layer 2 — FFI seam (opaque handles + structured records)         │
│   - UniFFI Objects:   ContractProvidersBuilder, UnprovenTx,      │
│                       ProvenTx, FinalizedTx, providers           │
│   - napi-rs External: same shapes, brand-typed via `unique       │
│                       symbol`                                    │
└──────────────────────────────────────────────────────────────────┘
                              ↓
┌──────────────────────────────────────────────────────────────────┐
│ Layer 1 — Rust core (RFC 0005)                                   │
│   - ContractProviders<P, D, Z, F, W, M>, ErasedProviders,        │
│     UnprovenTx, ProvenTx, FinalizedTx, capability traits         │
└──────────────────────────────────────────────────────────────────┘
```

Layer 1 is shipped (RFC 0005). Layers 2 and 3 are this RFC.

The split lets each layer use the right idiom for its job:
- Layer 1 uses Rust's full type system — phantom-typed bon builder, generic providers, native typed phases.
- Layer 2 uses UniFFI's Object handles + napi-rs `External` — both of which produce branded, opaque, foreign-side-immutable handles. No types-across-the-wire fantasy; just opaque-pointer plumbing.
- Layer 3 re-introduces compile-time guarantees in each host's native idiom. The host language carries the guarantee; the wire format is dumb.

### Layer 2 — FFI seam contract

Five concrete shapes cross the seam:

| Shape | UniFFI form | napi-rs form | Foreign brand |
|---|---|---|---|
| `UnprovenTx` | `interface UnprovenTx` (Object) | `External<Arc<UnprovenTx>>` | `unique symbol` |
| `ProvenTx` | `interface ProvenTx` (Object) | `External<Arc<ProvenTx>>` | `unique symbol` |
| `FinalizedTx` | `interface FinalizedTx` (Object) | `External<Arc<FinalizedTx>>` | `unique symbol` |
| `ErasedProviders` | `interface ContractProviders` (Object) | `#[napi] class ContractProviders` | (host-specific class) |
| `ProvidersBuilder` | `interface ProvidersBuilder` (Object) | `#[napi] class ProvidersBuilder` | (host-specific class) |

Each `Tx` shape exposes:
- `static fromBytes(bytes: Vec<u8>) -> Self` — the persistence-boundary constructor.
- `toBytes() -> Vec<u8>` — for callers who need wire bytes (write to disk, send over a non-FFI channel).
- No mutators; immutable after construction.

The foreign caller never round-trips bytes between phases. Provider callbacks now receive and return typed handles:

```rust
// Before (RFC 0005 Phase 3 FFI surface — still bytes):
async fn prove_tx(&self, unproven_tx_bytes: Vec<u8>, ...) -> Result<Vec<u8>>;

// After (this RFC):
async fn prove_tx(&self, unproven: Arc<UnprovenTx>, ...) -> Result<Arc<ProvenTx>>;
```

Two performance consequences:
1. The per-FFI-call `tagged_serialize` / `tagged_deserialize` regression Phase 3 introduced is **gone**. Bytes are serialized at most once across the whole pipeline (the existing `OnceLock<Vec<u8>>` cache in `tx_phase.rs` covers this).
2. The host language sees opaque handles, **cannot construct them ad-hoc**, must round-trip through `fromBytes`. Phase mismatch is impossible to express.

`ProvidersBuilder` is an Object on both surfaces. It exposes one setter per slot, and `.build()` returns either `ContractProviders` (success) or throws (slot missing). This is **runtime enforcement at the FFI seam**. Layer 3 wraps this and re-introduces compile-time enforcement in each host's native idiom.

### Layer 2 — error model

Errors propagate as language-native exception types:

```rust
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum BuildError {
    #[error("missing required provider slot: {slot}")]
    MissingSlot { slot: String },
    #[error("phase mismatch: expected {expected}, got {actual}")]
    PhaseMismatch { expected: String, actual: String },
    #[error(transparent)]
    Runtime(#[from] ContractRuntimeError),
}
```

Maps to Swift `enum BuildError: Error`, Kotlin `sealed class BuildError : Exception`, TS `class BuildError extends Error`. Variant names identical across all three for greppability.

### Layer 3 — TypeScript (`@moonproof/providers`)

Published as a separate npm package. Depends on `moonproof-native-runtime` (the napi-rs-emitted package).

#### Branded handle types

```ts
// Mirrors what napi-rs `External<T>` already emits, just exposed as
// re-exports with friendlier names for the public API.
import type { ExternalObject } from 'moonproof-native-runtime';
import type { UnprovenTxRust, ProvenTxRust, FinalizedTxRust }
  from 'moonproof-native-runtime';

export type UnprovenTx = ExternalObject<UnprovenTxRust>;
export type ProvenTx = ExternalObject<ProvenTxRust>;
export type FinalizedTx = ExternalObject<FinalizedTxRust>;

// Static constructors — only path to obtain a handle from bytes.
export const UnprovenTx = {
  fromBytes(b: Uint8Array): UnprovenTx { /* napi call */ },
  toBytes(tx: UnprovenTx): Uint8Array { /* napi call */ },
} as const;
// Same for ProvenTx, FinalizedTx.
```

The `ExternalObject<T>` type is napi-rs's emission, brand-typed via `unique symbol` — user code cannot construct one. Phase mismatch (`balanceTx(unprovenTx)`) is a TS compile error.

#### Phantom-typed providers builder

Modeled on Kysely's typestate. Each setter flips a bit in the type parameter; `.build()`'s receiver type requires every bit set:

```ts
import { ProvidersBuilder } from 'moonproof-native-runtime';

declare const _required: unique symbol;
type Required = { readonly [_required]: true };

export class TypedBuilder<
  Set extends Partial<Record<Slot, Required>> = {},
> {
  private constructor(private inner: ProvidersBuilder) {}

  static create(): TypedBuilder<{}> {
    return new TypedBuilder(new ProvidersBuilder());
  }

  privateState(p: PrivateStateProvider): TypedBuilder<Set & { privateState: Required }> {
    this.inner.setPrivateState(p);
    return this as never;
  }
  publicData(p: PublicDataProvider): TypedBuilder<Set & { publicData: Required }> {
    this.inner.setPublicData(p);
    return this as never;
  }
  // ... one method per required slot.

  // The receiver type makes `build` only callable when every slot is set.
  build(
    this: TypedBuilder<{
      privateState: Required;
      publicData: Required;
      zkConfig: Required;
      proof: Required;
      wallet: Required;
      midnight: Required;
    }>,
  ): ContractProviders {
    return this.inner.build();
  }
}
```

Forgetting a slot is a TS compile error pointing at the missing field. Setting the same slot twice is allowed (last write wins) but that's a builder semantics question, not a type-system gap.

#### Capability slicing for free functions

```ts
// Functions declare exactly which slots they need.
export function readContractState(
  providers: Pick<ContractProviders, 'publicData'>,
  address: ContractAddress,
): Promise<ContractState> { /* ... */ }
```

Tests construct `Pick`-shaped mocks instead of stubbing the whole bag.

#### Capability slicing for generated dapp code

Codegen-rust emits Rust code that uses `Arc<ErasedProviders>`. The TS analog (a separate `moonproof-codegen-ts` package, scoped out of this RFC but unblocked by it) can emit:

```ts
export class CounterContract {
  static async deploy(
    providers: Pick<ContractProviders, 'proof' | 'wallet' | 'midnight' | 'zkConfig'>,
    args: CounterDeployArgs,
  ): Promise<DeployedCounter> { /* ... */ }
}
```

Each generated method declares its capability slice. Compile-time guarantee at every call site.

### Layer 3 — Swift (`MoonproofProviders`)

Shipped as a Swift package alongside the UniFFI-generated XCFramework. Targets Swift 5.9+ for `~Copyable`.

#### Branded handle types via struct wrappers

The UniFFI-generated `interface UnprovenTx` is a class. We wrap it in a `~Copyable` struct so consume-on-use is enforceable:

```swift
import MoonproofRuntimeFFI  // UniFFI-generated module.

public struct UnprovenTx: ~Copyable {
    @usableFromInline let inner: MoonproofRuntimeFFI.UnprovenTx
    private init(_ inner: MoonproofRuntimeFFI.UnprovenTx) { self.inner = inner }

    public static func fromBytes(_ bytes: Data) throws -> UnprovenTx {
        UnprovenTx(try MoonproofRuntimeFFI.UnprovenTx.fromBytes(bytes: [UInt8](bytes)))
    }

    public consuming func toBytes() throws -> Data {
        Data(try inner.toBytes())
    }
}

public struct ProvenTx: ~Copyable { /* ... */ }
public struct FinalizedTx: ~Copyable { /* ... */ }
```

The `consuming` keyword on `toBytes` reflects that consuming the bytes consumes the handle. Use `borrowing` for non-consuming reads.

#### Typestate builder via `~Copyable` + phantom state

```swift
public enum NoPrivateState {}
public enum HasPrivateState {}
// ... NoPublicData, HasPublicData, ... NoMidnight, HasMidnight.

public struct ProvidersBuilder<PS, PD, ZK, P, W, M>: ~Copyable {
    @usableFromInline let inner: MoonproofRuntimeFFI.ProvidersBuilder
    private init(_ inner: MoonproofRuntimeFFI.ProvidersBuilder) { self.inner = inner }

    public static func empty() -> ProvidersBuilder<
        NoPrivateState, NoPublicData, NoZkConfig, NoProof, NoWallet, NoMidnight
    > {
        ProvidersBuilder(MoonproofRuntimeFFI.ProvidersBuilder())
    }
}

extension ProvidersBuilder where PS == NoPrivateState {
    public consuming func privateState(_ p: PrivateStateProvider)
      -> ProvidersBuilder<HasPrivateState, PD, ZK, P, W, M>
    {
        inner.setPrivateState(p)
        return ProvidersBuilder<HasPrivateState, PD, ZK, P, W, M>(inner)
    }
}
// ... extension per slot.

extension ProvidersBuilder where
    PS == HasPrivateState, PD == HasPublicData, ZK == HasZkConfig,
    P == HasProof, W == HasWallet, M == HasMidnight
{
    public consuming func build() throws -> ContractProviders {
        ContractProviders(try inner.build())
    }
}
```

`build` is callable only when every phantom is its `Has*` variant. Setting a slot twice would require the inverse extension (`HasPrivateState` → `HasPrivateState`); we deliberately don't expose that — the resulting compile error pushes the user to drop the duplicate call.

The `consuming` modifier on `privateState` (etc.) means each setter is a one-shot move — Swift won't let you keep the old builder around after a setter call. Mirrors bon's typestate move semantics exactly.

#### Streaming subscriptions via AsyncSequence

UniFFI exposes subscriptions as callback-driven. Wrap with `AsyncStream`:

```swift
extension ContractProviders {
    public func contractStateStream(address: ContractAddress) -> AsyncStream<ContractState> {
        AsyncStream { continuation in
            let handle = inner.subscribeContractState(address: address) { state in
                continuation.yield(state)
            }
            continuation.onTermination = { _ in handle.cancel() }
        }
    }
}
```

Then user code uses `for await state in providers.contractStateStream(address:)` — fully native to Swift Concurrency.

### Layer 3 — Kotlin (`moonproof-providers`)

Shipped as a Kotlin Multiplatform module with JVM + Android targets.

#### Branded handle types via `value class`

```kotlin
@JvmInline
public value class UnprovenTx internal constructor(internal val inner: MoonproofUnprovenTx) {
    public companion object {
        public fun fromBytes(bytes: ByteArray): UnprovenTx =
            UnprovenTx(MoonproofUnprovenTx.fromBytes(bytes))
    }
    public fun toBytes(): ByteArray = inner.toBytes()
}

@JvmInline public value class ProvenTx internal constructor(internal val inner: MoonproofProvenTx) { /* ... */ }
@JvmInline public value class FinalizedTx internal constructor(internal val inner: MoonproofFinalizedTx) { /* ... */ }
```

Kotlin's `value class` gives us nominal protection (`UnprovenTx` is *not* assignment-compatible with `MoonproofUnprovenTx`) at zero runtime cost — it's erased to the underlying handle JNI-side. Phase mismatch is a Kotlin compile error.

#### Sealed-interface transaction phases (alternative API)

For users who prefer pattern-matching over phantom-typed handles:

```kotlin
public sealed interface Tx {
    public val bytes: ByteArray

    public data class Unproven internal constructor(internal val handle: MoonproofUnprovenTx) : Tx {
        override val bytes: ByteArray get() = handle.toBytes()
    }
    public data class Proven internal constructor(internal val handle: MoonproofProvenTx) : Tx {
        override val bytes: ByteArray get() = handle.toBytes()
    }
    public data class Finalized internal constructor(internal val handle: MoonproofFinalizedTx) : Tx {
        override val bytes: ByteArray get() = handle.toBytes()
    }
}

public fun submit(tx: Tx.Finalized): TxHash = /* ... */
// `when (tx) { is Tx.Unproven -> ..., is Tx.Proven -> ..., is Tx.Finalized -> ... }` is exhaustive.
```

Both APIs compile from the same UniFFI surface — sealed-interface form is sugar over the value-class form. Recommend exposing both; let the user pick.

#### `@DslMarker` builder

Modeled on Ktor's routing DSL:

```kotlin
@DslMarker
public annotation class ProvidersDsl

@ProvidersDsl
public class ProvidersBuilder internal constructor() {
    private val inner = MoonproofProvidersBuilder()
    public var privateState: PrivateStateProvider? = null
    public var publicData: PublicDataProvider? = null
    public var zkConfig: ZkConfigProvider? = null
    public var proof: ProofProvider? = null
    public var wallet: WalletProvider? = null
    public var midnight: MidnightProvider? = null
    public var logger: LoggerProvider? = null

    internal fun build(): ContractProviders {
        inner.setPrivateState(requireNotNull(privateState) { "providers { privateState = … } is required" })
        inner.setPublicData(requireNotNull(publicData) { "providers { publicData = … } is required" })
        inner.setZkConfig(requireNotNull(zkConfig) { "providers { zkConfig = … } is required" })
        inner.setProof(requireNotNull(proof) { "providers { proof = … } is required" })
        inner.setWallet(requireNotNull(wallet) { "providers { wallet = … } is required" })
        inner.setMidnight(requireNotNull(midnight) { "providers { midnight = … } is required" })
        logger?.let { inner.setLogger(it) }
        return ContractProviders(inner.build())
    }
}

public fun providers(init: ProvidersBuilder.() -> Unit): ContractProviders =
    ProvidersBuilder().apply(init).build()
```

Used:
```kotlin
val p = providers {
    privateState = InMemoryPrivateStateProvider()
    publicData   = IndexerPublicDataProvider(indexerUrl)
    zkConfig     = FileSystemZkConfigProvider(zkDir)
    proof        = MoonproofProofProvider(engine)
    wallet       = FacadeWalletProvider(coinPK, encPK)
    midnight     = NodeClientMidnightProvider(nodeClient)
}
```

The Kotlin enforcement is **runtime** with comprehensive error messages, not compile-time. This is the deliberate choice — Kotlin Contracts API is still experimental, sealed-progressive types would force ten extension classes, and the runtime-check + IDE-friendly DSL pattern is what Ktor / Exposed / kotlinx.serialization users expect. Mirrors Phase 4's "ergonomic > maximally strict" call.

## Codegen and SSOT strategy

### Two SSOTs, one CI parity check

- **Swift + Kotlin**: UniFFI procedural macros on `crates/ffi-uniffi/src/runtime_providers.rs`.
- **TypeScript**: napi-rs procedural macros on `packages/native-runtime/src/providers.rs`.

Each ecosystem's binding is generated from a Rust crate that re-exports the runtime's typed surface. This is the existing arrangement — we keep it.

The CI parity check is new. Add `xtask ffi-parity-check` (one binary, ~200 lines):

1. Parse the UniFFI UDL emitted by `cargo run --bin uniffi-bindgen scaffolding`.
2. Parse the napi-rs `index.d.ts` emitted by `napi-rs`'s build step.
3. Cross-reference: every shape on one side must exist on the other (modulo language-idiomatic name munging — `ContractProviders` ↔ `ContractProviders`).
4. Cross-reference: every method signature on one side must have a structurally-equivalent counterpart on the other.

When the check fails, the offender is whichever surface introduced a shape the other doesn't expose. CI blocks on it; trait evolution becomes a 2-file change instead of a "hope you remembered both" change.

A `parity.toml` file lists exemptions (e.g., `prove_and_seal_tx` is uniffi-only because it's a wallet-FFI escape hatch). Exemptions are reviewed at RFC time, not in unrelated PRs.

### Spike: `uniffi-bindgen-react-native` for unified SSOT

Phase 5 of this RFC (separately scoped, gated on Phase 1-4 success):
- Evaluate `uniffi-bindgen-react-native` as a single source of truth for TS + Swift + Kotlin together.
- Success criterion: emits a TS surface within 10% of what the napi-rs generator produces, with no perf regressions on the hot path (prove → balance → submit).
- Outcome if success: drop napi-rs as a separate SSOT; everything flows from UniFFI. Outcome if failure: keep the parity check; document for future revisit.

## Phased rollout

Each phase ships independently with green CI across all three ecosystems. No half-states.

### Phase 1 — Layer 2 typed handles at the FFI seam (~3 days)

- ffi-uniffi: expose `UnprovenTx`, `ProvenTx`, `FinalizedTx` as UniFFI Objects with `static fromBytes` + `toBytes`.
- napi-rs: same shapes via `External<Arc<...>>` + `#[napi]` static methods.
- Provider callback signatures in both surfaces switch from `Vec<u8>` / `Buffer` to typed handles.
- Internal `OnceLock` byte cache is reused — `to_tagged_bytes` becomes a no-op when bytes are already cached.
- Acceptance: existing Swift / Kotlin / TS integration tests pass after a one-line refactor (`tx.bytes` → `tx.toBytes()`). The bytes-on-every-call regression Phase 3 of RFC 0005 introduced is gone.

Commit: `feat(ffi): typed transaction phases at FFI seam`.

### Phase 2 — Layer 2 builder Object (~2 days)

- ffi-uniffi: `interface ProvidersBuilder` Object with one setter per slot + `build()` returning `interface ContractProviders` or throwing `MissingSlot`.
- napi-rs: same as `#[napi] class ProvidersBuilder`.
- Existing `ContractProvidersBuilder` (the hand-rolled fluent builder) is replaced by this thin wrapper around the new Object surface; old setter names preserved for backwards compatibility, marked `@deprecated` for removal in next major.
- Acceptance: foreign callers see runtime errors with clear "missing slot X" messages. Existing positional / named constructor patterns still work via deprecated shims.

Commit: `feat(ffi): builder object surface (runtime-enforced)`.

### Phase 3 — Layer 3 TypeScript facade (~4 days)

- New package `packages/moonproof-providers-ts/` (published as `@moonproof/providers`).
- Phantom-typed `TypedBuilder<Set>` wrapping the napi-rs `ProvidersBuilder`.
- Branded handle re-exports.
- `Pick<>`-based capability slicing helpers.
- Vitest suite covering: missing-slot compile errors (via `@ts-expect-error` assertions), phase-mismatch compile errors, capability-slice substitution.
- Migration guide for existing consumers (one section per breaking change).

Commit: `feat(ts): @moonproof/providers — phantom-typed builder + branded phases`.

### Phase 4 — Layer 3 Swift facade (~5 days)

- New Swift package `bindings/swift/MoonproofProviders/`.
- `~Copyable` `ProvidersBuilder<PS, PD, ZK, P, W, M>` with phantom-state extensions.
- `~Copyable` handle structs.
- `AsyncSequence` bridges for subscriptions.
- XCTest suite covering: phantom-state compile errors (via `// expected-error: …` annotations), `consuming` enforcement, async stream cancellation.

Commit: `feat(swift): MoonproofProviders — ~Copyable typestate + AsyncSequence streams`.

### Phase 5 — Layer 3 Kotlin facade (~3 days)

- New Kotlin module `bindings/kotlin/moonproof-providers/`.
- `value class` handles + sealed-interface phases (both APIs exposed).
- `@DslMarker` builder.
- JUnit / kotest suite covering: type mismatch on phase, value-class no-boxing assertions on the hot path, DSL nested-receiver isolation.

Commit: `feat(kotlin): moonproof-providers — value-class phases + DSL builder`.

### Phase 6 — CI parity check (~2 days)

- `xtask ffi-parity-check` binary.
- `parity.toml` config with documented exemptions.
- GitHub Actions / xtask workflow integration.
- Run on every PR touching `crates/ffi-uniffi/**` or `packages/native-runtime/**`.

Commit: `ci(ffi): parity check across uniffi + napi surfaces`.

### Phase 7 — uniffi-bindgen-react-native spike (gated, ~1 week)

- Evaluate `uniffi-bindgen-react-native` against the parity-checked output.
- Document gaps, perf, ergonomic differences vs napi-rs.
- Decision point: adopt as unified SSOT, or stay with two SSOTs + parity check.
- This phase doesn't ship code unless the spike succeeds.

Commit: `docs: uniffi-bindgen-react-native spike — adopt|defer`.

## Non-goals

- **Compile-time enforcement of capability slicing across the FFI seam.** TS / Swift / Kotlin can declare slice types via `Pick<>` / protocol composition / interface intersection on the host side, but the FFI seam itself sees the full bag. Slicing is a host-language ergonomic, not an FFI guarantee.

- **Deprecating bytes-form access entirely.** Some consumers persist transactions to disk between sessions, send them over non-FFI channels (e.g., a TS dapp posting to a partner's REST API), or feed them into other tooling. `toBytes` / `fromBytes` stay in every layer.

- **Enforcing `consuming` semantics in the napi-rs path.** TS / JS doesn't have move-only types and won't get them. Phase mismatch is caught by branded handle types, not by consume-on-use. (Swift gets the stronger guarantee via `~Copyable`; TS settles for "you can't construct a fake handle".)

- **Reaching 100% codegen-driven SSOT in this RFC.** Phase 7 is a spike, not a commitment. Two-SSOT-plus-parity-check is the load-bearing design.

- **Compose multiplatform / iOS Compose for the Kotlin side.** Out of scope. Library code, not UI.

## FFI considerations

| Concern | Resolution |
|---|---|
| UniFFI doesn't support generics | Monomorphize at the Rust boundary; expose concrete types per (Rust generic instantiation, host language) pair. |
| napi-rs Buffer copies in Electron | Documented in package README; avoid hot-path Buffer construction on Electron targets. Use `External<T>` handles where possible. |
| Error variant alignment | Hand-mapped via `thiserror` + `uniffi::Error` + parallel napi-rs error types; CI parity check catches misalignment. |
| Async cancellation | UniFFI doesn't support native cancel; Swift / Kotlin wrap with explicit cancel-flag closures. TS uses `AbortController`. Documented in each facade's README. |
| Custom-type brand loss | Re-introduced on host (Kotlin `value class`, Swift wrapper struct, TS `unique symbol`). |
| `.d.ts` emission gaps in napi-rs | `dtsHeaderFile` config + hand-written augmentation in `@moonproof/providers/src/index.d.ts.augment`. CI checks both files compile cleanly. |
| Async trait FFI bug ([uniffi-rs#2576](https://github.com/mozilla/uniffi-rs/issues/2576)) | Pin UniFFI to ≥0.29.5 once fixed; in the interim, work around by lifting async trait methods to async free functions. |

## Rollback

Each phase keeps host-side test suites green. If Phase 4 (Swift) lands ergonomic regressions in iOS partner integrations, revert that phase only — Phases 1-3 stand independently. Phase 1 (typed handles at FFI seam) is the only one with backwards-incompatible wire shape; if it has to revert, the bytes-form FFI surface stays via the `@deprecated` shims through the next major version.

## Open questions

- **Should we publish `@moonproof/providers` as a single package, or split into `@moonproof/providers-core` + `@moonproof/providers-typed`?** Single package keeps install simpler; split lets users opt into the phantom-typed surface separately. Defer to Phase 3 implementation; revisit before npm publish.

- **Should the Swift facade depend on `pointfreeco/swift-composable-architecture`'s `@DependencyClient`, or hand-roll the closure-property providers struct?** Hand-rolling is ~100 lines, no transitive deps. TCA dependency adds 2MB to the binary but gives users a familiar pattern. Defer; suggest hand-roll for v1, TCA bridge as separate module if community asks.

- **Kotlin Multiplatform target list — JVM only, or JVM + Android + iOS (via Kotlin Native to UniFFI)?** Kotlin Native UniFFI bindings exist but are less mature. Defer to Phase 5; suggest JVM + Android for v1, Native as Phase 7+ if measured demand.

- **Should the parity check be opinionated about field-by-field equivalence, or just structural shape match?** Field-level catches more drift but generates noisier failures on cosmetic naming differences. Defer to Phase 6 implementation; target structural match with named exemptions.

- **uniffi-bindgen-react-native** outcome (Phase 7) gates whether we eventually consolidate to one SSOT or keep two.

## Research and references

### UniFFI

- [UniFFI guide — Object types](https://mozilla.github.io/uniffi-rs/latest/types/interfaces.html)
- [UniFFI guide — Records](https://mozilla.github.io/uniffi-rs/0.27/udl/structs.html)
- [UniFFI guide — Custom types](https://mozilla.github.io/uniffi-rs/latest/types/custom_types.html)
- [UniFFI guide — Async/Future support](https://mozilla.github.io/uniffi-rs/latest/futures.html)
- [UniFFI guide — Throwing errors](https://mozilla.github.io/uniffi-rs/0.27/udl/errors.html)
- [UniFFI guide — Object reference internals](https://mozilla.github.io/uniffi-rs/latest/internals/object_references.html)
- [UniFFI guide — FFI converter traits](https://mozilla.github.io/uniffi-rs/latest/internals/ffi_converter_traits.html)
- [UniFFI guide — Upgrading 0.28→0.29](https://mozilla.github.io/uniffi-rs/next/Upgrading.html)
- [Builder pattern with uniffi — community discussion](https://users.rust-lang.org/t/builder-pattern-with-uniffi/134336)
- [uniffi-rs#2576 — async runtime annotation propagation](https://github.com/mozilla/uniffi-rs/issues/2576)
- [uniffi-rs#2108 — flat_error RustBuffer regression](https://github.com/mozilla/uniffi-rs/issues/2108)
- [uniffi-rs#1873 — errors as callback parameters](https://github.com/mozilla/uniffi-rs/issues/1873)
- [uniffi-rs#2752 — Kotlin pointer-only FFI experiment](https://github.com/mozilla/uniffi-rs/issues/2752)
- [uniffi-bindgen-react-native](https://github.com/jhugman/uniffi-bindgen-react-native)

### napi-rs

- [napi-rs v3 announcement](https://napi.rs/blog/announce-v3)
- [napi-rs External type](https://napi.rs/docs/concepts/external)
- [napi-rs structured enums](https://napi.rs/docs/concepts/enum)
- [napi-rs#2036 — structured enum support](https://github.com/napi-rs/napi-rs/issues/2036)
- [napi-rs TypedArray semantics](https://napi.rs/docs/concepts/typed-array)
- [napi-rs lifetime guide](https://napi.rs/docs/concepts/understanding-lifetime)
- [napi-rs ThreadsafeFunction](https://napi.rs/docs/concepts/threadsafe-function)
- [napi-rs functions and callbacks blog post](https://napi.rs/blog/function-and-callbacks)
- [napi-rs types overwrite](https://napi.rs/docs/concepts/types-overwrite)
- [napi-rs#2246 — TypeName missing from .d.ts](https://github.com/napi-rs/napi-rs/issues/2246)
- [napi-rs#1087 — type vs value emission](https://github.com/napi-rs/napi-rs/issues/1087)
- [napi-rs#1920 — Electron Memory Cage](https://github.com/napi-rs/napi-rs/issues/1920)

### TypeScript

- [Kysely getting started](https://kysely.dev/docs/getting-started)
- [Effect Brand](https://effect-ts.github.io/effect/effect/Brand.ts.html)
- [Effect branded types guide](https://effect.website/docs/code-style/branded-types/)
- [TypeScript branded types](https://www.learningtypescript.com/articles/branded-types)
- [The Next Generation of Branded Types in TypeScript](https://dev.to/ahrjarrett/the-next-generation-of-branded-types-in-typescript-54jg)
- [microsoft/TypeScript#33038 — unique brand PR](https://github.com/microsoft/TypeScript/pull/33038)

### Swift

- [SE-0289 — result builders](https://github.com/swiftlang/swift-evolution/blob/main/proposals/0289-result-builders.md)
- [SE-0390 — noncopyable types](https://github.com/swiftlang/swift-evolution/blob/main/proposals/0390-noncopyable-structs-and-enums.md)
- [HackingWithSwift — result builders](https://www.hackingwithswift.com/swift/5.4/result-builders)
- [HackingWithSwift — noncopyable structs and enums](https://www.hackingwithswift.com/swift/5.9/noncopyable-structs-and-enums)
- [Swiftology — typestate, the new design pattern](https://swiftology.io/articles/typestate/)
- [SwiftLee — @ViewBuilder explained](https://www.avanderlee.com/swiftui/viewbuilder/)
- [pointfreeco/swift-composable-architecture](https://github.com/pointfreeco/swift-composable-architecture)
- [Macro Bonanza: Dependencies — Point-Free](https://www.pointfree.co/blog/posts/120-macro-bonanza-dependencies)
- [apple/swift-async-algorithms](https://github.com/apple/swift-async-algorithms)
- [Introducing Swift Async Algorithms — swift.org blog](https://www.swift.org/blog/swift-async-algorithms/)

### Kotlin

- [Kotlin docs — type-safe builders](https://kotlinlang.org/docs/type-safe-builders.html)
- [Kotlin docs — sealed classes and interfaces](https://kotlinlang.org/docs/sealed-classes.html)
- [Kotlin docs — inline value classes](https://kotlinlang.org/docs/inline-classes.html)
- [Kotlin contracts API](https://kotlinlang.org/api/core/kotlin-stdlib/kotlin.contracts/)
- [Kotlin contracts — Baeldung](https://www.baeldung.com/kotlin/contracts)
- [Ktor — type-safe routing](https://ktor.io/docs/type-safe-routing.html)
- [Building type-safe DSLs with Kotlin](https://carrion.dev/en/posts/building-type-safe-dsls/)

### Codegen / SSOT

- [bytecodealliance/wit-bindgen](https://github.com/bytecodealliance/wit-bindgen)
- [WebAssembly Component Model — WIT design](https://component-model.bytecodealliance.org/design/wit.html)
- [bytecodealliance/jco](https://github.com/bytecodealliance/jco)
- [Aleph-Alpha/ts-rs](https://github.com/Aleph-Alpha/ts-rs)
- [specta-rs/specta](https://github.com/specta-rs/specta)
- [tauri-apps/tauri-bindgen](https://github.com/tauri-apps/tauri-bindgen)
- [MatsDK/TauRPC](https://github.com/MatsDK/TauRPC)
- [Cap'n Proto vs FlatBuffers vs SBE](https://capnproto.org/news/2014-06-17-capnproto-flatbuffers-sbe.html)
- [FlatBuffers benchmarks](https://flatbuffers.dev/benchmarks/)

### Industry precedent

- [Deno FFI fundamentals](https://docs.deno.com/runtime/fundamentals/ffi/)
- [denoland/deno_bindgen](https://github.com/denoland/deno_bindgen)
- [stripe/stripe-node](https://github.com/stripe/stripe-node)
- [aws/aws-sdk-js-v3](https://github.com/aws/aws-sdk-js-v3)
- [Supabase — generating TypeScript types](https://supabase.com/docs/guides/api/rest/generating-types)
