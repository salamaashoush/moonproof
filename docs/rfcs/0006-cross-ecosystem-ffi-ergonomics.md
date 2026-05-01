# RFC 0006 — FFI seam ergonomics + multi-language coverage

| Status | Implemented |
|---|---|
| Author | (pending) |
| Created | 2026-05-01 |
| Implemented | 2026-05-01 |
| Phase | Cross-cutting; touches `crates/ffi-uniffi/src/`, `packages/native-runtime/src/`, plus CI for multi-language binding publish |
| Supersedes | — |
| Builds on | RFC 0005 (providers ergonomics refactor) — exports its compile-time guarantees across the FFI seam **without** per-language facade packages |

## Summary

RFC 0005 landed compile-time-enforced typed-phase + typestate providers in the Rust core. The FFI / napi surface is unchanged: foreign callers still see runtime-checked builders + bytes-form transactions, plus the per-call `tagged_serialize` regression Phase 3 of RFC 0005 introduced.

This RFC fixes that **at the FFI seam itself**, not via hand-written per-language facade packages. Six concrete improvements to `crates/ffi-uniffi/src/` and `packages/native-runtime/src/` cause the auto-generated bindings in **every** UniFFI-supported language (Swift, Kotlin, Python, Ruby, C#, Go) plus the napi-rs TS surface to ship native-feeling ergonomics with phase safety, fluent builders, structured errors, and capability slicing — **without writing per-language Swift / Kotlin / TS / Python / Ruby / C# / Go facade packages**.

The deliberate sacrifice: no compile-time required-slot enforcement on the host side. `.build()` errors are runtime-checked with a structured `BuildError` enum that maps to native exception types. In return: zero hand-rolled per-language code, zero per-language drift surface, every UniFFI-supported language ships with the same ergonomic baseline.

## Motivation

Concrete asymmetries after RFC 0005:

1. **Per-call `tagged_serialize` regression on every FFI callback.** RFC 0005 Phase 3 typed the Rust pipeline; the FFI adapters now serialize to bytes on the way out and deserialize on the way back on every provider callback. Pre-Phase-3 the bytes flowed through unchanged. Net wire cost on the FFI seam went up.

2. **Phase mismatch is a runtime error in every host.** A TS / Swift / Kotlin / Python / Ruby / C# / Go caller that hands `UnprovenTx`-shaped bytes where `FinalizedTx` bytes were expected gets a downstream "BAD_REQUEST" from the Midnight node. Rust callers get a compile error.

3. **Builder errors are runtime, not compile-time.** Hand-rolled `ContractProvidersBuilder` in `ffi-uniffi/src/runtime_builtin_providers.rs` errors at `.build()` time with stringly-typed error messages. No structured info to pattern-match on.

4. **No capability slicing across the seam.** Foreign callers always pass the full `ContractProviders` bag; functions cannot declare "I only need proof + wallet" the way Rust functions can via `<C: HasProof + HasWallet>`.

5. **Each ecosystem only gets bytes.** UniFFI auto-generates Swift / Kotlin / Python / Ruby. Third-party generators (NordSecurity) cover C# and Go. napi-rs covers TS. **Seven host languages, all currently see bytes-form transactions.** A single FFI-side improvement propagates to all seven.

## Background research

### UniFFI 0.29.x — what's free, what isn't

- **`#[uniffi::Object]` opaque handles** project to native class types in every host, identity-equal, methods round-trip to Rust. Use for stateful values you don't want the host to introspect. ([UniFFI guide — interfaces](https://mozilla.github.io/uniffi-rs/latest/types/interfaces.html))
- **`Arc<Self>` returning methods** project to method chaining in every host. Builders work natively without per-host code.
- **`#[derive(uniffi::Error)]` enums** project to: Swift `enum: Error`, Kotlin `sealed class : Exception`, Python exception class hierarchy, Ruby exception classes, C# exception class with typed properties, Go error struct with type-assert variants.
- **Async fn** is first-class on Swift / Kotlin / Python (since 0.29). C# / Go via third-party generators support callback-based async; Ruby async coverage is partial.
- **Generics across the wire are not supported.** Monomorphize at boundary.
- **Custom-type brand loss is unavoidable** at the FFI ABI level — newtypes project to underlying primitives. Re-introducing brands per host requires hand-written wrappers (rejected as scope here).

### Multi-language generator coverage

| Language | Generator | Maturity |
|---|---|---|
| Swift | first-party (mozilla/uniffi-rs) | production (Mozilla, Bitwarden, Mullvad ship from this) |
| Kotlin (JVM + Android) | first-party | production |
| Python | first-party | production (Mozilla Glean ships from this) |
| Ruby | first-party | maintained, lower QA bar |
| C# / .NET | [NordSecurity/uniffi-bindgen-cs](https://github.com/NordSecurity/uniffi-bindgen-cs) | production (Nord ships from it) |
| Go | [NordSecurity/uniffi-bindgen-go](https://github.com/NordSecurity/uniffi-bindgen-go) | production |
| TypeScript | napi-rs (current) OR [`uniffi-bindgen-react-native`](https://github.com/jhugman/uniffi-bindgen-react-native) (spike) | production |

### What we explicitly reject

- **Per-language ergonomic facade packages** (the original RFC 0006 v1 plan). Cost: 7 hand-written packages × yearly maintenance. Benefit: compile-time-enforced typestate + native idioms (DSL, `~Copyable`, etc.). Rejected because the maintenance multiplier across 7 ecosystems outweighs the ergonomic delta over runtime-checked-builder-with-structured-error.
- **Compile-time required-slot enforcement at the host language level.** Would force per-host typestate code (TS phantom types, Swift `~Copyable`, Kotlin sealed-progressive types, Python `Literal` overloads, etc.). Ergonomic gain real but per-host cost real too. Defer to a future RFC if specific consumer demand emerges.
- **WIT / WebAssembly Component Model as the SSOT.** No first-party Swift or Kotlin support in 2026.

## Design

### Six FFI seam improvements

All edits land in `crates/ffi-uniffi/src/` (UDL/proc-macro side) and `packages/native-runtime/src/` (napi-rs side). No new packages, no per-language facades.

#### 1. Typed transaction phases as opaque handles

Replace bytes-form provider trait method signatures with `Arc<UnprovenTx>` / `Arc<ProvenTx>` / `Arc<FinalizedTx>` typed handles. Reuse the `OnceLock<Vec<u8>>` cache from RFC 0005's `tx_phase.rs` so bytes serialize at most once across the whole pipeline.

```rust
#[derive(uniffi::Object)]
pub struct UnprovenTx { /* ... */ }
#[uniffi::export]
impl UnprovenTx {
    #[uniffi::constructor]
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Arc<Self>, RuntimeError> { /* ... */ }
    pub fn to_bytes(&self) -> Vec<u8> { /* ... */ }
}

// Provider trait (Phase 3 → Phase 6 of providers refactor).
#[uniffi::export(callback_interface, async_runtime = "tokio")]
#[async_trait]
pub trait ProofProvider: Send + Sync {
    async fn prove_tx(&self, tx: Arc<UnprovenTx>, config: ProveTxConfig)
        -> Result<Arc<ProvenTx>, RuntimeError>;
}
```

End result in every host language: `prove_tx` takes a typed handle that the host cannot construct from a wrong-phase value. Phase mismatch → compile error in TS / Swift / Kotlin / Python (with mypy / pyright) / C# / Go. Bytes path only at persistence boundary via `from_bytes` / `to_bytes`.

#### 2. Fluent builder via `Arc<Self>`-returning setters

Replace the hand-rolled `ContractProvidersBuilder` with a `#[uniffi::Object]` whose setters return `Arc<Self>`. UniFFI projects this as method chaining in every host.

```rust
#[derive(uniffi::Object, Default)]
pub struct ContractProvidersBuilder { /* interior mutability */ }

#[uniffi::export]
impl ContractProvidersBuilder {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> { Arc::new(Self::default()) }

    pub fn private_state(self: Arc<Self>, p: Arc<dyn PrivateStateProvider>) -> Arc<Self> {
        self.set_private_state(p);
        self
    }
    pub fn public_data(self: Arc<Self>, p: Arc<dyn PublicDataProvider>) -> Arc<Self> { /* ... */ }
    pub fn zk_config(self: Arc<Self>, p: Arc<dyn ZkConfigProvider>) -> Arc<Self> { /* ... */ }
    pub fn proof(self: Arc<Self>, p: Arc<dyn ProofProvider>) -> Arc<Self> { /* ... */ }
    pub fn wallet(self: Arc<Self>, p: Arc<dyn WalletProvider>) -> Arc<Self> { /* ... */ }
    pub fn midnight(self: Arc<Self>, p: Arc<dyn MidnightProvider>) -> Arc<Self> { /* ... */ }
    pub fn logger(self: Arc<Self>, p: Arc<dyn LoggerProvider>) -> Arc<Self> { /* ... */ }

    pub fn build(&self) -> Result<Arc<ContractProviders>, BuildError> { /* ... */ }
}
```

Host-side ergonomics for free:

| Language | Call site |
|---|---|
| TS / JS | `new ContractProvidersBuilder().privateState(p).proof(p).wallet(w).midnight(m).build()` |
| Swift | `ContractProvidersBuilder().privateState(p).proof(p).wallet(w).midnight(m).build()` |
| Kotlin | `ContractProvidersBuilder().privateState(p).proof(p).wallet(w).midnight(m).build()` |
| Python | `ContractProvidersBuilder().private_state(p).proof(p).wallet(w).midnight(m).build()` |
| Ruby | `ContractProvidersBuilder.new.private_state(p).proof(p).wallet(w).midnight(m).build` |
| C# | `new ContractProvidersBuilder().PrivateState(p).Proof(p).Wallet(w).Midnight(m).Build()` |
| Go | `NewContractProvidersBuilder().PrivateState(p).Proof(p).Wallet(w).Midnight(m).Build()` |

Naming follows each language's convention via UniFFI's auto-munging. Reads native in every host. **No per-language facade.**

#### 3. Structured `BuildError` + `RuntimeError` enums

```rust
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum BuildError {
    #[error("required provider slot missing: {slot}")]
    MissingSlot { slot: String },
    #[error("provider rejected during build: {provider}: {reason}")]
    ProviderRejected { provider: String, reason: String },
}
```

Maps to:
- Swift: `enum BuildError: Error { case missingSlot(slot: String); case providerRejected(provider: String, reason: String) }` — pattern-match in `do/catch`.
- Kotlin: `sealed class BuildError : Exception { class MissingSlot(val slot: String) : BuildError(); ... }` — pattern-match in `try/catch` + `when`.
- Python: `class BuildError(Exception): ...` with `class MissingSlot(BuildError)` subclass per variant. `match err: case MissingSlot(slot=s):` works (PEP 634+).
- Ruby: `class BuildError < StandardError` with subclass per variant; `case e; in MissingSlot then ...` works (Ruby 3.0+).
- C#: exception class hierarchy with structured properties. `catch (BuildException.MissingSlot ex when ex.Slot == "proof")` pattern-match.
- Go: error struct + variant predicates. `var missing *MissingSlotError; if errors.As(err, &missing) { fmt.Println(missing.Slot) }`.

**Native error idiom in every host, free from one Rust definition.**

#### 4. Capability accessor objects

Slice the `ContractProviders` bag at the FFI surface so foreign functions can ask for just the slice they need.

```rust
#[uniffi::export]
impl ContractProviders {
    pub fn proof(&self) -> Arc<dyn ProofProvider> { self.proof.clone() }
    pub fn wallet(&self) -> Arc<dyn WalletProvider> { self.wallet.clone() }
    pub fn midnight(&self) -> Arc<dyn MidnightProvider> { self.midnight.clone() }
    // ... etc.
}

#[uniffi::export]
pub async fn submit_call_tx(
    proof: Arc<dyn ProofProvider>,
    wallet: Arc<dyn WalletProvider>,
    midnight: Arc<dyn MidnightProvider>,
    options: SubmitCallOptions,
) -> Result<TxId, RuntimeError> { /* ... */ }
```

Foreign callers pass `providers.proof()` / `providers.wallet()` etc. Test mocks fill only the needed slots. **Capability slicing works in every host without per-host facade code.**

#### 5. Async fn + native streams

Already supported by UniFFI 0.29 (Swift / Kotlin / Python). C# and Go via NordSecurity generators support callback-based async. Subscriptions exposed as callback interfaces; each host's idiomatic stream type wraps them at the consumer level if needed (Swift `AsyncStream`, Kotlin `Flow` via `callbackFlow { ... }`, Python `asyncio.Queue`-bridged async iterator, etc.) — but **the wrappers are user-side concerns, not packaged by us**.

#### 6. Doc comments + naming pass

Rust `///` doc comments project into IDE tooltips on every host. Audit the existing FFI surface for:
- Method names that munge poorly across snake_case → camelCase / PascalCase.
- Doc comments that assume Rust context.
- Type names that conflict with host stdlib types (`Result`, `Error`, `String` etc. — UniFFI generates non-conflicting names automatically; we avoid name shadowing where possible).

Half-day audit pass, low-risk polish.

## What every host language gets

After this RFC ships, foreign callers in **all** UniFFI-supported languages get:

| Capability | Mechanism |
|---|---|
| Phase mismatch is a host-language compile error | Opaque handle types (`UnprovenTx` etc.) — host can't construct fake instances |
| Fluent method-chaining builder | `Arc<Self>`-returning setters in `ContractProvidersBuilder` |
| Structured exceptions with typed payloads | `#[derive(uniffi::Error)]` enum variants with associated data |
| Capability slicing on free functions | Accessor methods on `ContractProviders` returning specific provider handles |
| Native async / await | UniFFI 0.29 async fn, NordSecurity callback async for C# / Go |
| Bytes form available at persistence boundary | `from_bytes` / `to_bytes` on each transaction phase handle |
| Zero per-call serde regression | `OnceLock<Vec<u8>>` cache from RFC 0005's `tx_phase.rs`, reused at FFI |

What every host language **doesn't** get from this RFC:

- Compile-time required-slot enforcement on `.build()` (runtime check with `BuildError::MissingSlot { slot }`).
- Move-only / consume-on-use semantics on transaction handles (Swift could get this with `~Copyable` wrappers; rejected as out-of-scope per-language facade work).
- Per-host DSL syntactic sugar (Kotlin `@DslMarker`, Swift result builders). Method chaining is the universal idiom.

These are accepted gaps. Re-evaluate per-host facades if a specific consumer measures the pain.

## Phased rollout

| # | Phase | Days | Touches |
|---|---|---|---|
| 1 | Typed-handle FFI seam (Object types for `UnprovenTx` / `ProvenTx` / `FinalizedTx`; provider trait sigs switch to handles) | 3 | `crates/ffi-uniffi/src/runtime_providers.rs`, `packages/native-runtime/src/callbacks.rs` |
| 2 | Fluent `Arc<Self>` builder + structured `BuildError` enum | 2 | Same files + `crates/ffi-uniffi/src/runtime_builtin_providers.rs` |
| 3 | Capability accessor methods on `ContractProviders` | 1 | Same files |
| 4 | Doc-comment + naming polish pass | 1 | Same files |
| 5 | Multi-language CI publish: Python, Ruby, C#, Go via UniFFI generators (Swift + Kotlin + TS already ship) | 3 | New: `xtask/src/ffi_publish.rs`, GitHub Actions workflow, `packages/moonproof-{py,rb,cs,go}/` skeletons |
| 6 | Drop deprecated bytes-form provider methods after one release cycle of overlap | 1 | Same files |

**Total: 11 days.** Ships ergonomic + efficient FFI for **all 7 host languages** (TS / Swift / Kotlin / Python / Ruby / C# / Go) from one set of Rust annotations.

Each phase keeps `cargo test --workspace` green and the existing Swift / Kotlin / TS smoke tests green. Phase 5 adds new smoke tests in Python (pytest) / Ruby (minitest) / C# (xunit) / Go (`go test`) under `tests/ffi-smoke/<lang>/`.

## FFI considerations

| Concern | Resolution |
|---|---|
| UniFFI doesn't support generics | Monomorphize at boundary. `ContractProviders` is the only concrete type exposed; the typed `ContractProviders<P, D, Z, F, W, M>` from RFC 0005 stays Rust-internal. |
| Custom-type brand loss | Out of scope — accepted limitation. Branded primitives (Address, TxHash) project to underlying bytes / strings on the host side. |
| napi-rs Buffer copy on Electron | Documented in `packages/native-runtime/README.md`. Use opaque handles in hot paths. |
| Async cancellation | UniFFI doesn't support native cancel; expose explicit cancel handle on subscription Objects, host wraps with `AbortController` / Task cancellation / context cancellation. |
| Error variant alignment across 7 languages | One `#[derive(uniffi::Error)]` enum is one source of truth — UniFFI projects the same variants to every host. |
| Multi-language CI publish | `xtask ffi-publish` runs each generator (`uniffi-bindgen swift`, `kotlin`, `python`, `ruby`, `uniffi-bindgen-cs`, `uniffi-bindgen-go`, `napi build`) in parallel and publishes to the appropriate registry per language. |

## Rollback

Each phase keeps host-side tests green. If Phase 1 (typed handles) causes regressions in a specific host, revert that phase only; bytes-form FFI surface stays via `@deprecated` shims through one release cycle. Phases 2-6 are additive within the typed-handle surface.

## Non-goals

- Per-language ergonomic facade packages (`@moonproof/providers-ts`, `MoonproofProviders` Swift package, `moonproof-providers` Kotlin module, etc.). Future RFC if needed.
- Compile-time required-slot enforcement on `.build()` in any host. Runtime + structured-error.
- WIT / Component Model as the SSOT. Watch the space; not load-bearing.
- Single-source codegen replacement for napi-rs (deferred — `uniffi-bindgen-react-native` spike is a future-RFC topic, not here).
- Capability-slice compile-time enforcement at the FFI seam (host functions ask for specific provider handles, but a missing capability is a runtime error, not a compile error).

## Open questions

- **Should we publish C# and Go binaries officially**, or document them as "third-party generators, run yourself"? Mozilla doesn't publish official C# / Go from their `uniffi-rs`; users do it. Argument for publishing: completeness. Argument against: maintenance burden when NordSecurity generators lag UniFFI version. Decide at Phase 5.
- **`uniffi-bindgen-react-native` adoption** to collapse TS path into UniFFI SSOT — separate future RFC; not in scope here.
- **Branded primitive types via host wrappers** (Kotlin `value class Address`, Swift typed wrapper around `Data`, Python `NewType`, etc.). Ergonomic gain real, per-host cost real. Defer per-host evaluation; not in scope here.

## Research and references

### UniFFI

- [UniFFI guide — Object types](https://mozilla.github.io/uniffi-rs/latest/types/interfaces.html)
- [UniFFI guide — Async/Future support](https://mozilla.github.io/uniffi-rs/latest/futures.html)
- [UniFFI guide — Throwing errors](https://mozilla.github.io/uniffi-rs/0.27/udl/errors.html)
- [UniFFI guide — Custom types](https://mozilla.github.io/uniffi-rs/latest/types/custom_types.html)
- [UniFFI guide — Object reference internals](https://mozilla.github.io/uniffi-rs/latest/internals/object_references.html)

### Multi-language generators

- [NordSecurity/uniffi-bindgen-cs](https://github.com/NordSecurity/uniffi-bindgen-cs)
- [NordSecurity/uniffi-bindgen-go](https://github.com/NordSecurity/uniffi-bindgen-go)
- [jhugman/uniffi-bindgen-react-native](https://github.com/jhugman/uniffi-bindgen-react-native)
- [napi-rs v3 announcement](https://napi.rs/blog/announce-v3)
- [napi-rs External type](https://napi.rs/docs/concepts/external)

### Industry precedent for "improve FFI seam, not facades"

- **Mozilla Application Services** (Glean, autopush, fxa-client) ships a single `#[uniffi::export]` Rust core to Swift / Kotlin / Python / JS without per-language facade packages. Method chaining + structured errors are the canonical pattern. Reference architecture for moonproof's chosen approach.
- **Bitwarden SDK** ([bitwarden/sdk-internal](https://github.com/bitwarden/sdk-internal)) — same pattern: UniFFI Rust core, multi-language clients, no per-language ergonomic wrapper packages. Method chaining + structured errors.
- **Mullvad VPN client** — UniFFI Rust core shared between Swift (iOS) and Kotlin (Android). No per-language facade packages.

These three production codebases all chose the same path this RFC chooses. None of them ship per-host phantom-typed builder libraries; all rely on UniFFI's auto-generated method-chaining + structured-error idioms.

## Lessons learned (added on implementation)

The implementation deviated from the original phased plan in several places. Documenting here so the next FFI surface refactor doesn't re-discover the same constraints.

### napi-rs typed-handle bidirectional flow needs a custom `FromNapiValue` extractor

The original Phase 1 plan called for `External<Arc<UnprovenTx>>` to flow both ways across the napi callback wire. That doesn't work in napi-rs 3.x:

- `External<T>` only implements `ToNapiValue` (Rust → JS), not `FromNapiValue`.
- `ExternalRef<T>` implements both directions but holds an internal `*mut External<T>` whose `obj` field is `pub(crate)`, so there's no public way to extract the inner `Arc<T>` back out.
- `Reference<T>` (napi class instance) is `!Send` because the napi reference's `Drop` must run on the JS thread, so it can't cross the threadsafe-function channel that bridges the JS thread to the awaiting Rust task.

The shipped design: `Reference<UnprovenTx>` for Rust → JS (constructed on the JS thread inside the threadsafe-function `build_callback` transformer using `JavaScriptClassExt::into_reference`), and a custom `FromNapiValue` impl on a `Send`-able extractor type (`ProvenTxIn`, `FinalizedTxIn`) that calls `napi_unwrap` on the JS thread and lifts only the inner `Arc<RtProvenTx>` out before crossing back. Only the `Send`-friendly `Arc` actually crosses the thread boundary.

### Builder factory name `from` collides with Python's reserved keyword

The original Phase 3 plan used `ProofProvider.from(delegate)` as the host-callback factory. UniFFI's Python bindgen auto-escapes `from` to `_from`, so Python hosts ended up calling `ProofProvider._from(...)` — ugly. Renamed to `from_delegate(...)` for keyword safety across every host language.

### Drop standalone built-in classes; collapse into static factories on the unified Provider class

Original plan: keep `MoonproofProofProvider` / `FacadeWalletProvider` / etc. as standalone classes alongside the new typed-handle Object. Reality: that left two parallel hierarchies (built-in classes + callback adapters) with the builder needing `use_*` (built-in) / `set_*` (callback) variants per slot — twice the API surface.

Final shape: one unified Provider class per slot (`ProofProvider`, `WalletProvider`, ..., 7 total). Built-ins and host callbacks both produce instances via static factory methods (`inProcess`, `stateless`, `indexer`, `nodeClient`, `inMemory`, `filesystem`, `fromDelegate`, ...). Builder collapses to a single `with_*` per slot taking the unified class. Adding a new built-in impl in the future is just adding another factory method — no new public type to learn.

### Drop the `Moonproof` prefix from internal type names

`MoonproofProofProvider` (in-process prover wrapping `ProverEngine`) was renamed to `InProcessProofProvider` mid-Phase-3. The `Moonproof*` prefix inside the moonproof codebase was redundant — type names should describe what they DO (`InProcessProofProvider` says "this proves in-process"), not who shipped them.

### Rename `*ProviderCallback` traits → `*ProviderDelegate`

The trait the host implements is the canonical "delegate pattern" — an object that implements an interface on behalf of another. "Callback" implied a single function (and was particularly misleading for the multi-method traits like `PrivateStateProviderDelegate` with 13 methods). Renamed to `*ProviderDelegate` everywhere; factory parameter renamed `callback` → `delegate` to match.

### Ruby remains blocked upstream

UniFFI 0.31's Ruby bindgen still rejects `callback interface` declarations (mozilla/uniffi-rs#3010). Our entire provider architecture rides on callback interfaces, so Ruby coverage is documented in `scripts/test-bindings.sh` as blocked-upstream. Will re-enable when Mozilla ships the fix.

### Capability accessors + sliced free function pattern stayed minimal

Phase 3's `query_contract_state_via(public_data, address)` is the only capability-sliced free function shipped. The pattern is proven; adding more sliced functions for other read-only operations is a follow-up.

### Doc comments deliberately host-neutral

Removed every `Rust trait` / `Rust core` mention from `#[uniffi::export]` doc comments. Hosts (Python / Swift / Kotlin / etc.) now see "interface" everywhere; reads native in every binding generator's tooltip output. Coding rule added to CLAUDE.md: never reference RFC numbers / phase labels in source code (planning artifacts, not source documentation).
