# RFC 0001 — Multi-language FFI bridges

| Status | Draft / Experimental |
|---|---|
| Author | (pending) |
| Created | 2026-04-25 |
| Phase | Post-runtime (after Phase 7 cleanup) |
| Supersedes | — |

## Summary

Expose `moonproof-runtime` (and its underlying wallet / proof / indexer crates) as **idiomatic native libraries in every host language we care about, using two tools and only two**:

- **UniFFI** (Mozilla, plus its third-party bindgen ecosystem) — covers Python, Kotlin, Swift, Ruby (first-party); Go, C#, Java, Dart, Kotlin Multiplatform, React Native, Node (third-party). One Rust crate annotated with `#[uniffi::export]` proc-macros, N generated bindings — the bindgen reads the cdylib's metadata in library-mode regardless of declaration mode.
- **NAPI-RS** — Node / Bun / Deno only. Already in place via `packages/native-proof`. Kept on its own tool because UniFFI's Node bindings are still "early development" and NAPI-RS produces materially better JS today.

That's it. Two tools, one Rust runtime, every host language we want covered.

The goal: any host-language app that currently uses `@midnight-ntwrk/*` JS packages (or wants Midnight bindings in its native language) can swap to a moonproof binding and get the same surface at native speed, without a JavaScript sidecar in the loop.

## Motivation

### Why now

1. **The runtime is real.** As of Phase 7 the `moonproof-runtime` crate is end-to-end on-chain validated (`contract_deploy_and_call_reaches_in_block`, `mint_then_shielded_transfer_reaches_in_block`). It is a stable codegen / FFI target rather than a moving one.
2. **Demand is asymmetric across languages.** The Midnight ecosystem today has mature TS bindings and nothing else of comparable depth. Python (data tooling), JVM (mobile + enterprise), Swift (iOS), and Go / .NET (services) are entirely uncovered. A wallet/contract SDK in those languages is the kind of leverage that grows the platform faster than building yet another TS feature.
3. **The Rust core was designed for this.** RULES.md §6 explicitly says "Rust is the core. NAPI and WASM are thin wrappers." This RFC is the natural extension — same principle, more host targets.

### Why a structured proposal

Six host languages multiplied by six concerns each (build, package, distribute, test, version, document) is 36 small decisions. Made ad-hoc, they diverge. Made in writing, they cohere. Each per-language binding becomes a focused PR rather than an architecture conversation.

## Non-goals

- **A new RPC layer.** This is about in-process FFI bridges to the existing Rust crates. There is no out-of-process moonproof daemon; that's a different proposal.
- **A new on-chain feature.** No new behavior — this is the same Moonproof runtime exposed across host languages.
- **Compact contract codegen.** Generating idiomatic per-language bindings *for individual contracts* (à la what `compactc` does for TS) is a separate RFC (RFC 0004 — `moonproof-codegen`). This RFC exposes the **crate surfaces** plus a runtime-loaded `deploy_from_ir(json, witnesses)` entry point that hosts can use for any contract at runtime; RFC 0004 generates typed per-contract clients on top of that primitive.

## Background — why not the tree-sitter approach

[`tree-sitter`](https://tree-sitter.github.io/) is the canonical "one C library, N language wrappers" project. It's tempting to copy. It would not work for moonproof at acceptable cost.

Tree-sitter exposes ~10 functions through `tree_sitter.h`, all synchronous, returning either primitive values or opaque handles to a `TSTree` / `TSNode`. The data model — parse trees — is essentially one shape. The C ABI suits it perfectly.

`moonproof-runtime` exposes:

- **Async everywhere.** `submit_tx`, `prove`, `subscribe_*` all return futures.
- **Streams.** Indexer subscriptions are unbounded async streams of typed events.
- **Callbacks back into the host.** Hosts supply signing providers, private-state stores, proving providers — Rust calls *into* the host language and awaits results.
- **Rich typed payloads.** `Intent`, `TransferRecipe`, `ContractState`, `ZkConfig`, `ProofPreimage`, dozens of typed errors. Not bytes-in/bytes-out.

Forcing all of this through a flat C ABI strips every type guarantee and ergonomic affordance. Hosts would marshal everything through `(handle, byte_buffer)` pairs and reconstruct types on each side. We'd pay FFI ceremony AND lose host-language idiom — the worst of both worlds.

The alternative — per-host-language native bridges, each generating idiomatic bindings — is the pattern Mozilla landed on for `application-services` (sync, places, logins, autofill) shipped to hundreds of millions of devices via the `UniFFI` framework. It's the same shape this RFC adopts.

## Proposed architecture

### Two layers

```
                      Host application (Python/JS/Kotlin/…)
                                   │
                                   │ idiomatic native API
                                   ▼
                       ┌─────────────────────────┐
                       │  Per-host binding crate │   ← thin, no business logic
                       │  (PyO3 / NAPI-RS / …)   │
                       └────────────┬────────────┘
                                    │
                                    │ Rust function calls
                                    ▼
                      ┌──────────────────────────────┐
                      │  moonproof-runtime           │   ← single source of truth
                      │  + moonproof-wallet          │
                      │  + moonproof-prover          │
                      │  + moonproof-indexer-client  │
                      │  + moonproof-node-client     │
                      └──────────────────────────────┘
```

The bridge layer **never** holds business logic — RULES.md §6 enforced. A binding contains: type conversions, async runtime bridging, error mapping, and stream adaptation. Anything else belongs in the Rust core.

### Per-host tooling

UniFFI's reach is broader than the original draft of this RFC implied. First-party support covers Kotlin / Swift / Python / Ruby; third-party bindgen crates extend it to Go, C#, Dart, Java, Kotlin-Multiplatform (via Gobley), JavaScript / React Native, and Node. See [mozilla/uniffi-rs#third-party-foreign-language-bindings](https://github.com/mozilla/uniffi-rs#third-party-foreign-language-bindings) for the canonical list.

This collapses most of the per-host tooling decision into one question: **UniFFI everywhere, or per-host native bindings?** The honest answer is "UniFFI everywhere it's mature enough; per-host native bindings only where UniFFI either doesn't exist yet or is meaningfully worse."

| Host | Tool | Maintainer | Reason |
|---|---|---|---|
| Node / Bun / Deno | **NAPI-RS** | community, mature | Already in place (`packages/native-proof`). UniFFI's Node bindings are explicitly tagged "early development" — NAPI-RS produces measurably more idiomatic JS today (real `Promise`s, native async support, `ThreadsafeFunction`, `Buffer` interop). Re-evaluate once UniFFI Node lands stable. |
| Python | **UniFFI** (first-party) | Mozilla | Drops the original draft's PyO3 recommendation. UniFFI's Python is first-party, supports async via callback interfaces, and removes one binding crate from the matrix. Trade: slightly less idiomatic than hand-written PyO3 (no native `dataclass` derives, type stubs are coarser). Worth it for the maintenance reduction. *Re-evaluate per use case if Python users want richer typing.* |
| Java / Kotlin | **UniFFI** (first-party for Kotlin/JVM); optionally **Gobley** for Kotlin Multiplatform | Mozilla / Gobley project | Kotlin/JVM straight from UniFFI gates Android adoption. If we want to ship Kotlin/Native for iOS too (avoiding a separate Swift binding), Gobley extends UniFFI to Kotlin Multiplatform. Vanilla Java exists via [`IronCoreLabs/uniffi-bindgen-java`](https://github.com/IronCoreLabs/uniffi-bindgen-java) — useful for legacy JVM consumers that aren't on Kotlin. |
| Swift | **UniFFI** (first-party) | Mozilla | Built-in. Async via Swift `async/await` integration. xcframework distribution. Already proven by Mozilla's iOS apps. |
| Ruby | **UniFFI** (first-party) | Mozilla | Built-in. Lower-priority target; ships free from the same crate metadata. |
| Go | **[NordSecurity/uniffi-bindgen-go](https://github.com/NordSecurity/uniffi-bindgen-go)** | NordSecurity | Replaces the original draft's `cbindgen + cgo` recommendation. Maintained by NordSecurity (NordVPN), used in their production VPN clients — meaningful production signal for a third-party binding. Avoids the awkward hand-written cgo layer. |
| C# / .NET | **[NordSecurity/uniffi-bindgen-cs](https://github.com/NordSecurity/uniffi-bindgen-cs)** | NordSecurity | Replaces the original draft's `csbindgen` recommendation. Same maintainer story as Go (NordVPN production use). UniFFI's call-back model gives us native `Task<T>` async semantics. |
| Dart / Flutter | **[NiallBunting/uniffi-rs-dart](https://github.com/NiallBunting/uniffi-rs-dart)** | single-maintainer | Single-maintainer status means more risk than the NordSecurity bindings; we keep the binding generated and run smoke tests but document the upstream-stability caveat. |
| React Native | **[jhugman/uniffi-bindgen-react-native](https://github.com/jhugman/uniffi-bindgen-react-native)** | community | Generates JS bindings against React Native's Hermes Turbo Modules AND a `wasm-bindgen` crate for the browser. Folds the existing WASM browser story into the same crate's metadata whenever a consumer wires it up. |

**Architectural simplification vs the original draft:** five host languages (Python, Kotlin, Swift, Ruby, plus Java if we want it) come from one crate via Mozilla-maintained UniFFI proc-macros. Two more (Go, C#) come from the same crate via NordSecurity-maintained third-party bindgen tools — one extra dependency per target, no per-language hand-written bridge. Every bindgen runs in **library mode**, reading the cdylib's embedded metadata, so the declaration style (proc-macro `#[uniffi::export]` annotations vs the legacy `.udl` file) is invisible to host languages. Only Node stays on its own tool (NAPI-RS) for now.

That's a much smaller maintenance footprint than the original draft proposed. The main thing we lose is the slightly-better-than-UniFFI Python idiom that PyO3 would have given us — survivable, and reversible later if we judge the trade was wrong.

### Maturity / risk profile per third-party binding

| Binding | Maintainer | Production reference | Risk for moonproof |
|---|---|---|---|
| Go (NordSecurity) | NordSecurity team | NordVPN client | Low — corporate-backed, used in shipped product |
| C# (NordSecurity) | NordSecurity team | NordVPN client | Low — same |
| Java (IronCoreLabs) | IronCoreLabs team | IronCore products | Low-moderate — corporate-backed but smaller scale |
| Kotlin Multiplatform (Gobley) | open-source project | community | Moderate — gate on adoption signal before committing |
| Dart (NiallBunting) | single maintainer | unknown | Higher — hold for now |
| Node (livekit/criccomini) | LiveKit / single maintainer | early | Higher — stay on NAPI-RS |

The corporate-backed third-party bindings (NordSecurity Go and C#) are the ones that change the analysis. They convert "we'd have to maintain a hand-written cgo bridge" into "we add one tool to the toolchain and inherit production-grade output." That's the win this update encodes.

### Repository layout

```
moonproof/
├── crates/
│   ├── runtime/           ← existing
│   ├── wallet/            ← existing
│   ├── prover/            ← existing
│   ├── indexer-client/    ← existing
│   ├── node-client/       ← existing
│   │
│   ├── ffi-core/          ← NEW: shared FFI helpers (Tokio runtime singleton,
│   │                            error mapping, common type conversions). Optional
│   │                            but reduces duplication between the UniFFI
│   │                            crate and the NAPI-RS bindings.
│   │
│   └── ffi-uniffi/        ← NEW: UniFFI proc-macro annotations + scaffolding.
│                                 ONE crate covers Python / Kotlin / Swift / Ruby
│                                 / Go / C# (and optionally Java, Dart, Kotlin
│                                 Multiplatform). No separate ffi-python /
│                                 ffi-dotnet / ffi-go. Surface is declared via
│                                 `#[uniffi::export]` / `#[derive(uniffi::*)]`
│                                 annotations on real Rust types — no .udl file.
│
├── packages/
│   ├── native-proof/      ← existing — NAPI-RS for Node/Bun/Deno
│   ├── native-wallet/     ← NEW: NAPI-RS binding for wallet
│   ├── native-runtime/    ← NEW: NAPI-RS binding for runtime
│   ├── native-indexer/    ← NEW: NAPI-RS binding for indexer-client
│   └── sdk/               ← existing — TS facade re-exporting the native packages
│
├── bindings/
│   ├── python/            ← uniffi-bindgen-python output: .whl, sdist, examples
│   ├── kotlin/            ← uniffi-bindgen-kotlin output: AAR, Maven artifacts
│   ├── swift/             ← uniffi-bindgen-swift output: xcframework, SwiftPM
│   ├── ruby/              ← uniffi-bindgen-ruby output: gem
│   ├── go/                ← uniffi-bindgen-go (NordSecurity) output: Go module
│   └── dotnet/            ← uniffi-bindgen-cs (NordSecurity) output: NuGet
│
└── docs/
    └── rfcs/
        ├── 0001-multi-language-ffi-bridges.md  ← this file
        └── ...
```

Two directory namespaces:

- `crates/ffi-*` and `packages/native-*` hold the **source** (Rust + minimal host-language scaffolding).
- `bindings/<lang>/` holds the **distributable artifacts** (wheels, gems, AARs, NuGet packages, Go modules) plus any host-language-only example/README/test code that lives outside cargo. CI publishes from here.

This separation keeps cargo's view of the workspace clean (only Rust crates show up in `cargo build`) while giving each host-language ecosystem a natural home for their non-Rust artifacts.

## Async, streams, callbacks — the hard parts

Three concerns that don't compose trivially across host languages.

### Async

| Host | Mapping |
|---|---|
| Node/Bun | `napi::Promise` or `async fn` (NAPI-RS native support) |
| Python | `pyo3-asyncio::tokio::future_into_py` returns a Python awaitable |
| Kotlin | `suspend fun` mapped via UniFFI's continuation-style callback interface |
| Swift | `async fn` via UniFFI's `Foundation.Task` integration |
| Java | `CompletableFuture<T>` (UniFFI generates) |
| Go | Synchronous blocking call on cgo thread; user calls inside a goroutine. Documented limitation. |
| C# / .NET | `Task<T>` (csbindgen generates) |

The Tokio runtime itself is a **singleton inside the binding**, lazy-initialized on first call. Each binding pulls from `crates/ffi-core` to share the runtime so that across-binding scenarios (extremely rare but possible: e.g. Python embedding Node) don't multi-init.

### Streams

| Host | Mapping |
|---|---|
| Node/Bun | `AsyncIterator` / `ReadableStream` |
| Python | `async generator` (`async def __aiter__`) |
| Kotlin | `Flow<T>` |
| Swift | `AsyncStream<T>` |
| Java | `Flow.Publisher<T>` (Java 9+ Reactive Streams) |
| Go | Receive on `<-chan T` |
| C# / .NET | `IAsyncEnumerable<T>` |

Each is implemented by the binding crate as a thin adapter over `tokio_stream::Stream`. Per-language patterns in the binding source.

### Callback interfaces (signing provider, private-state provider)

Signing is the canonical case: the wallet needs to sign an Intent, but the host language holds the keys (via hardware wallet, KMS, or local store). Rust calls back into the host.

UniFFI calls these "callback interfaces" and supports them natively for Kotlin/Swift/Python/Ruby. PyO3 supports them via `Py<PyAny>` callbacks. NAPI-RS supports `ThreadsafeFunction`. Go and .NET need explicit pattern (function pointers across cgo, delegates across P/Invoke).

The Rust side defines:

```rust
// In moonproof-runtime or a new moonproof-host-callbacks crate:
#[uniffi::export(callback_interface)]
pub trait SigningProvider: Send + Sync {
    fn sign(&self, payload: Secret<Vec<u8>>) -> Result<Signature, SigningError>;
}
```

Each binding generates its host-side equivalent. The host implements it. The runtime calls it transparently.

#### `Send + Sync` is load-bearing — Schnorr nonce-reuse defense

The `Send + Sync` bound on `SigningProvider` is **not** a documentation note; it is a hard correctness property. Midnight uses Schnorr-style signatures (per `crates/wallet/src/unshielded/ledger_adapter.rs::sign_intent`), where signing two different payloads with the **same nonce** leaks the private key in the second signature. If the binding marshals signing requests across host threads (NAPI's `ThreadsafeFunction`, UniFFI's continuation-style callbacks, .NET delegates via `P/Invoke`) and the host-side implementation is not internally synchronized, two concurrent `sign(...)` calls can race the nonce derivation and produce a key-leaking pair.

Mitigations enforced at the FFI boundary:

1. **The trait carries `Send + Sync` always** — no opt-out. UniFFI's `#[uniffi::export(callback_interface)]` proc-macro and NAPI's `#[napi]` macro both require this; the binding generator refuses any callback interface without it.
2. **The signing-payload type is `Secret<Vec<u8>>`, not `Vec<u8>`** — see "Secret types across the FFI boundary" below.
3. **Each binding's generated host stub serializes calls into the host signer** by default — NAPI's `ThreadsafeFunction` queue, UniFFI's callback-interface single-threaded reentrant model, .NET's `lock(this)` wrapper. Hosts that want concurrency opt in by implementing `ParallelSigningProvider` (a separate trait that documents the responsibility).
4. **Test-suite gate**: every binding's contract-test harness includes a `concurrent_signing_does_not_reuse_nonces` test that drives 1000 parallel `sign(...)` calls and asserts no signature pair shares a nonce. Per RULES.md §11 (load-bearing tests), this test cannot be removed without an RFC.

#### Secret types across the FFI boundary

Three categories of secret material cross the bindings: signing payloads (above), keystore-decrypted seeds (RFC 0002), and dust-fee-balancing intermediate state (RFC 0003). They must not cross as raw `Vec<u8>` for two reasons:

- **`Debug` leaks**: `#[derive(uniffi::Record)]` types and `#[napi(object)]` types default to deriving `Debug`/`Display`. A host-language `print(client)` then dumps the secret to stdout, terminal scrollback, CI logs.
- **No zeroize on drop**: a raw `Vec<u8>` left in the FFI buffer pool stays in heap memory until the next allocator pass.

The boundary rule:

- **`Secret<T>` (defined in RFC 0002's `moonproof-keystore` crate) crosses FFI as an opaque handle, not as raw bytes.** The host receives a class with no public field accessors; methods on the handle (`.sign(payload)`, `.deploy()`, `.transfer(...)`) take typed args and never expose the inner bytes.
- **No `#[derive(uniffi::Record)]` / `#[napi(object)]` type containing a secret-bearing field auto-derives `Debug`.** UniFFI's proc-macros and our NAPI macros are configured to refuse the derive on types whose fields include any `Secret<T>`, `SigningKey`, `Mnemonic`, or `KeystoreEntry`. CI gate via a `clippy::missing_debug_implementations`-style lint that runs `cargo expand` over the binding crates.
- **Redaction happens before the value crosses the boundary**, not on the host side. UniFFI's `Display` traversal happens on the host; if a redaction layer lives only in Rust, the host bypasses it. Generated bindings emit a `Display` impl that prints `<Secret>` for any opaque secret handle.

This rule applies retroactively to RFC 0003's `MoonproofClient::wallet_state(...)` and `FeeBalancingConfig` — see RFC 0003's revisions for the consuming-side consequences.

## Type marshaling

Four categories of types the bridges have to carry:

1. **Primitives** (`u32`, `u64`, `bool`, `String`, `Vec<u8>`): trivial in every binding.
2. **Domain types** (`Intent`, `TransferRecipe`, `Block`, `ContractAction`, `BalanceSummary`): each binding generates a host-language equivalent — UniFFI from `#[derive(uniffi::Record)]` / `#[derive(uniffi::Enum)]` annotations, NAPI-RS via `#[napi(object)]`, PyO3 via `#[pyclass]`, csbindgen via attribute, cgo via hand-written C structs.
3. **Opaque handles** (`HDWallet`, `ProverEngine`, `Watcher<ContractRuntimeState>`): cross the boundary as opaque pointers / handles. Hosts get methods on a class but never see the inside.
4. **Secret-bearing types** (`Secret<T>`, signing keys, decrypted seeds, dust-fee state): always category 3 (opaque handle), never category 2. See "Secret types across the FFI boundary" above.

For (2), the binding crate is responsible for serialization symmetry — what goes in must come out the same shape. Property-based tests verify this per type per binding.

For (4), the rule is enforced at the binding-generator level: any `#[derive(uniffi::Record)]` struct, `#[napi(object)]` struct, or `#[pyclass]` whose fields transitively include a `Secret<T>` is rejected at codegen-time with a clear error message pointing the author at the opaque-handle alternative.

## Dynamic contract loading via `runtime-ir.json`

Per-contract typed clients (RFC 0004's codegen) require a generated wrapper per contract per host language. That's the right answer for production dapps that ship typed APIs to their users. It's the wrong answer for tooling, debuggers, CLIs, and orchestrators that need to deploy or call **arbitrary contracts** at runtime — they can't bake every contract into Rust at compile time.

The patched compactc fork (`salamaashoush/compact:feat/json-ir-emitter`) emits `compiler/runtime-ir.json` — a language-agnostic JSON IR carrying everything every host needs to deploy and call any Compact contract: type descriptors, ledger schema, witness signatures, per-circuit Statement/Expression body IR, ADT-Op invocations with pre-expanded VM op sequences, constructor initial-state. Schema spec at `compact/doc/runtime-ir.md`. The Rust consumer (`crates/runtime-ir`) is shipped with 10 round-trip tests across all moonproof + OwlID production fixtures.

This RFC exposes **one new entry point** on `MoonproofClient` (defined by RFC 0003) across every binding:

```rust
// In moonproof-app-sdk (RFC 0003) or moonproof-runtime-ir-driver:
#[uniffi::export]
impl MoonproofClient {
    /// Load a contract's IR from JSON, deploy it via the runtime,
    /// return a DeployedContract that hosts can call dynamically.
    pub async fn deploy_from_ir(
        &self,
        runtime_ir_json: String,
        witnesses: Arc<dyn Witnesses>,
    ) -> Result<DeployedContract, ClientError>;
}

#[uniffi::export(callback_interface)]
pub trait Witnesses: Send + Sync {
    /// Invoked by the runtime when a circuit calls a witness function.
    /// Args + return are JSON-shaped, decoded against `runtime-ir.json::witnesses[]`
    /// signatures at the boundary. Implementations live host-side and may hold
    /// secret state (the decrypted private state, host-stored keys, etc.).
    fn invoke(
        &self,
        witness_name: String,
        arguments_json: String,
    ) -> Result<String, WitnessError>;
}
```

The `Witnesses` trait follows the same shape as `SigningProvider` (see "Send + Sync is load-bearing" above): callback interface, `Send + Sync`, secret-bearing payloads cross only as opaque handles per "Secret types across the FFI boundary." UniFFI handles the trait-object marshaling natively; NAPI-RS uses `ThreadsafeFunction`; PyO3 uses `Py<PyAny>`. No new FFI primitives needed — both `String` (JSON) and callback-interface trait objects are first-class in every binding.

### What this enables for hosts

| Use case | Before (typed-only) | With `deploy_from_ir` |
|---|---|---|
| CLI: `moonproof call <contract> <circuit> -- <args>` | Hand-write a Rust dispatcher per contract | Read runtime-ir.json, decode args against `circuits[].arguments[]` types from `descriptors[<id>]`, dispatch via `deploy_from_ir(...)` then `call(...)`. One implementation handles every contract. |
| Python tooling: ad-hoc deploy-and-test scripts | Wait for RFC 0004's Python plugin to ship + per-contract codegen | `client.deploy_from_ir("./counter/runtime-ir.json", lambda name, args: ...)` works on day one of the Python binding. |
| Debugger / inspector that reads any contract | Per-contract code or fragile JS-output parsing | One JSON file per contract, walked by the debugger as typed Rust IR. |
| Browser / React Native dapp shell that loads contracts at runtime | Generated per-contract bundle | `deploy_from_ir` over the React Native UniFFI binding. |

### Relationship with RFC 0004 (codegen)

RFC 0004's typed per-contract clients are **sugar over `deploy_from_ir`**. The generated `CounterClient::increment()` method internally is `client.deploy_from_ir("./counter/runtime-ir.json", witnesses)` plus a typed wrapper that decodes args from native host types into JSON. Same execution path; different ergonomics. The two RFCs ship independently:

- This RFC's Phase A (Rust + NAPI binding) ships `deploy_from_ir` once `crates/runtime-ir-driver` (the IR interpreter — RFC 0003 Phase D) lands.
- RFC 0004's per-language plugins are unblocked by this; they generate code that calls `deploy_from_ir` with typed JSON encoders/decoders specific to each contract's signatures.
- Hosts that want the dynamic surface get it before any codegen plugin ships. Hosts that want types get them once their language's codegen plugin lands.

## Distribution

| Host | Package format | Artifact location | CI publishing |
|---|---|---|---|
| Node/Bun/Deno | npm | `npm registry` | `napi prepublish` (existing) |
| Python | wheels (per platform) + sdist | PyPI | `maturin publish` (or cibuildwheel for cross-platform wheels) |
| Kotlin / Java / Android | Maven AAR / JAR | Maven Central | Gradle plugin from UniFFI |
| Swift / iOS | SwiftPM + xcframework | GitHub Releases (xcframework binary) + Swift Package Index | UniFFI generator + `xcodebuild -create-xcframework` |
| Ruby | gem | RubyGems | UniFFI bindgen-ruby + `rake release` |
| Go | Go module + cgo | `pkg.go.dev` (vendored cdylib pulled at build) | Tagged releases on GitHub |
| C# / .NET | NuGet | nuget.org | csbindgen + `dotnet pack` |

**Distribution model** for native artifacts:

- **Statically link the cdylib** into each binding where the host's package format allows (Python wheels, Node `.node` files, Swift xcframeworks, .NET runtime packages). Avoids "you also need to install libmoonproof.so" friction.
- **Dynamically link** for Go (cgo's natural model) and Java (one shared `.so` / `.dylib` / `.dll` per platform shipped inside the JAR resources directory).

Per-platform binaries: `linux-x64-gnu`, `linux-aarch64-gnu`, `darwin-x64`, `darwin-aarch64`, `win32-x64-msvc`, `win32-aarch64-msvc`. WASM is a separate target (Node only, existing).

## Versioning

Three version axes:

1. **Rust crate version** (`moonproof-runtime = "x.y.z"`): canonical.
2. **Per-binding version**: tracks the Rust version. When `moonproof-runtime` bumps minor, every binding bumps minor in lockstep. Patch versions can drift per binding for binding-only fixes.
3. **Per-host-language ABI version**: incremented on FFI surface changes (any `#[uniffi::export]` signature change). Forces a major bump to the binding even if the runtime is patch-level.

A release script in `scripts/release-bindings.sh` drives all three from one canonical version source (probably the workspace `Cargo.toml`'s `[workspace.package].version`).

## Testing strategy

### Per-binding native tests

Each binding has its own host-language test suite. NAPI: existing Bun tests. PyO3: pytest. UniFFI: per-output (kotlinTest, XCTest, pytest, RSpec). cgo: `go test`. csbindgen: `xUnit`.

### Cross-binding contract tests

A **shared contract suite** in `tests/contract/` describes scenarios in language-agnostic form (JSON or YAML), and a per-binding harness runs them and asserts identical behavior. Example scenarios:

- "HDWallet from a known mnemonic at `m/44'/2400'/0'/0/0` produces the BIP32-test-vector private key" — must pass identically in all bindings.
- "Build a transfer recipe with two outputs, assert the total input value matches the expected" — must produce the same recipe across bindings.
- "Submit a counter-deploy + call against the harness, assert on-chain state changes" — runs in each binding, asserts equivalent end-state.

This pattern catches binding-specific drift (`String` vs `bytes` mismatch, async race in one runtime, etc.) that no per-binding test would notice.

### Integration tests against the harness

Existing `scripts/start-local-dev.sh` brings up the docker-compose stack. Each binding has at least one `#[ignore]`-equivalent gated test that runs against the live harness. Same skip-gracefully-when-down pattern as the Rust tests.

## Coverage

**Every public type and function from every Moonproof crate is exposed through every binding** — `moonproof-prover`, `moonproof-wallet`, `moonproof-runtime`, `moonproof-runtime-ir`, `moonproof-indexer-client`, `moonproof-node-client`, `moonproof-keystore`. The proc-macro-annotated `crates/ffi-uniffi` covers the full surface and every binding is generated from the same crate's cdylib metadata; there is no Python-first slice or staged-rollout carve-out.

The `moonproof-runtime-ir` crate's surface includes the `RuntimeIr` typed structures (so hosts can introspect a contract's signatures, ledger schema, witness signatures programmatically without re-parsing the JSON) plus the `deploy_from_ir` entry point on `MoonproofClient`. Both surfaces apply uniformly across every host language.

Where UniFFI hits a hard wall — generic types, lifetimes, foreign types pulled from `midnight-ledger` (orphan rule), trait-objects with associated types, async streams beyond simple iterators — the surface is wrapped as an opaque `interface` so the host still has a usable handle even when the inner type can't be lifted/lowered as a record. Hosts get methods on the handle, not raw fields, but the behavior is identical to calling Rust.

### Host-language coverage

| Host | Tool | Status |
|---|---|---|
| Node / Bun / Deno | NAPI-RS (existing `packages/native-proof`) | shipping |
| Python | UniFFI (Mozilla first-party) | shipping; `pip install moonproof` wheel |
| Kotlin / Java / Android | UniFFI (Mozilla first-party) | shipping |
| Swift / iOS | UniFFI (Mozilla first-party) | shipping |
| Go | uniffi-bindgen-go (NordSecurity) | shipping |
| C# / .NET | uniffi-bindgen-cs (NordSecurity) | binding generated; runtime gated on NordSecurity catching up to UniFFI 0.31 (their latest tag tops out at 0.29.4). Auto-unblocks on next bindgen release. |
| Ruby | UniFFI (Mozilla first-party) | binding skipped — UniFFI's Ruby bindgen does not yet support callback interfaces upstream. Re-enabled automatically once it does. |

Optional third-party bindgens — Kotlin Multiplatform (Gobley), Dart, React Native — work from the same cdylib metadata whenever the consumer wires them up; they share the surface with the languages above.

## Risks

- **API surface bloat** — if every binding adds host-specific extensions, the SDKs diverge. Mitigation: hard rule that all features land in the Rust core first, bindings only re-expose.
- **Breaking changes propagate slowly** — N bindings means N release cycles. Mitigation: synchronized release script; major bumps batched.
- **Test matrix size** — N bindings × M test scenarios × K platforms. CI cost real. Mitigation: contract test suite runs on PR, full per-binding suites on tag.

## Decision log

| Date | Decision | Rationale |
|---|---|---|
| 2026-04-25 | RFC drafted | Runtime is on-chain validated (Phase 7), making FFI surface stable enough to commit to. |
| 2026-04-25 | Revised "per-host tooling" matrix to use UniFFI for everything except Node | Original draft underrepresented UniFFI's reach: it has third-party bindgens for Go, C#, Dart, Java, Kotlin Multiplatform, React Native, and Node — see [`mozilla/uniffi-rs#third-party-foreign-language-bindings`](https://github.com/mozilla/uniffi-rs#third-party-foreign-language-bindings). Going UniFFI-everywhere collapses 4–5 hand-written bridge crates into one. We keep NAPI-RS for Node only because UniFFI's Node bindings are still "early development." Drops the original PyO3-for-Python recommendation in favor of the maintenance simplification (reversible if Python users push back on the type-stub idiom). |
| 2026-04-25 | Hardened FFI-boundary rules for secret material (post-review revision) | External security review surfaced three concrete attack scenarios crossing the FFI boundary: Schnorr nonce reuse via concurrent unsynchronized callbacks, `Debug`/`Display` leaks of seed material via host-language `print(client)`, and raw-byte `Vec<u8>` secrets persisting in heap pool. Three load-bearing rules added: `Send + Sync` always required on signing-callback traits with a `concurrent_signing_does_not_reuse_nonces` regression test; `Secret<T>` (RFC 0002) crosses FFI only as an opaque handle, never as raw bytes; `#[derive(uniffi::Record)]`/NAPI/PyO3 types containing transitive `Secret<T>` fields are rejected at codegen-time. Re-evaluate the NAPI-RS-vs-`uniffi-bindgen-react-native` decision once the latter ships stable Hermes Turbo Module support — could collapse Node back into the UniFFI-everywhere matrix. |
| 2026-04-25 | **Adopted UniFFI proc-macros as the declaration mode; dropped the `.udl` file** | Mozilla's current recommendation is `#[uniffi::export]` / `#[derive(uniffi::Record)]` etc. on real Rust types instead of a parallel `.udl` IDL file. Trying both during this RFC's implementation surfaced cumulative pain with UDL: (a) UDL parser only understands up to `i64` (no `i128`/`u128`) — wallet `Amount` had to marshal as decimal strings; (b) UDL allows one `namespace` block per file — every helper had to be folded into the same declaration; (c) `[Throws=X]` and `[Name=Y]` could not appear as separate brackets on a constructor; (d) plain `enum X { "A", "B" }` could not carry payloads — `NetworkId::Custom(label: String)` needed the heavier `[Enum] interface` form; (e) UniFFI's UDL-mode default async executor isn't Tokio, forcing a per-call `runtime.spawn(...)` wrapper to avoid `reqwest`/`subxt` panicking; (f) the orphan rule meant every foreign-crate type needed a local `Ffi*` mirror with `From` impls. Proc-macros eliminate (a)–(e) outright (full Rust type system, `#[uniffi::export(async_runtime = "tokio")]` per function, multiple namespaces / no namespace concept, native attribute syntax) and shrink (f) via `#[uniffi::remote(...)]`. Library-mode bindgen (which we already use) reads cdylib metadata regardless of declaration style, so Python / Kotlin / Swift / Ruby / Go / C# host APIs come out the same — only the Rust source side changes. The original "ONE `.udl` interface, N generated bindings" framing carries over as "one annotated crate, N generated bindings"; the audit-surface property is preserved by listing the exported symbols in `crates/ffi-uniffi/README.md` rather than a separate IDL file. |
| 2026-04-25 | **Added `MoonproofClient::deploy_from_ir(json, witnesses)` as a cross-FFI dynamic-loading primitive** | The patched compactc fork (`salamaashoush/compact:feat/json-ir-emitter`) emits `runtime-ir.json` — a language-agnostic IR carrying everything every host needs to deploy + call any Compact contract. The Rust consumer (`crates/runtime-ir`) is shipped with 10 round-trip tests across all moonproof + OwlID production fixtures. Adding `deploy_from_ir` as one new `#[uniffi::export]` entry point on `MoonproofClient` gives every host language a dynamic-loading path: tooling, CLIs, debuggers, and browser dapp shells can deploy any contract at runtime by passing the JSON, without per-contract codegen. Witnesses cross via the same callback-interface pattern as `SigningProvider` (with the same `Send + Sync` Schnorr-safety rules). RFC 0004's typed per-contract clients become **sugar** over this primitive — same execution path, typed wrappers per contract per language. Decouples this RFC's shipping order from RFC 0004's; hosts get the dynamic surface immediately, the typed surface as each language's codegen plugin lands. |

## Cross-references

- [`docs/RULES.md`](../RULES.md) — §6 ("Rust is the core. NAPI and WASM are thin wrappers") establishes the architectural principle this RFC extends.
- [`docs/VISION.md`](../VISION.md) — phase plan; this RFC slots in post-Phase 7 cleanup.
- [`crates/runtime/`](../../crates/runtime/) — the Rust source-of-truth.
- [`crates/runtime-ir/`](../../crates/runtime-ir/) — typed Rust consumer for compactc's `runtime-ir.json` (already shipped). Powers the `deploy_from_ir` dynamic-loading entry point this RFC exposes across every binding.
- [Patched compactc fork — `salamaashoush/compact:feat/json-ir-emitter`](https://github.com/salamaashoush/compact/tree/feat/json-ir-emitter) — emits `compiler/runtime-ir.json` next to existing TypeScript outputs. Schema spec at `compact/doc/runtime-ir.md`. Verified against all moonproof + OwlID production fixtures.
- [`packages/native-proof/`](../../packages/native-proof/) — existing NAPI-RS pattern used as template.
- [UniFFI](https://mozilla.github.io/uniffi-rs/) — Mozilla's docs.
- [UniFFI proc-macros](https://mozilla.github.io/uniffi-rs/latest/proc_macro/index.html) — `#[uniffi::export]` / `#[derive(uniffi::Record)]` etc.; the recommended declaration mode for new crates.
- [`mozilla/uniffi-rs#third-party-foreign-language-bindings`](https://github.com/mozilla/uniffi-rs#third-party-foreign-language-bindings) — canonical list of community bindgens for Go, C#, Dart, Java, KMP, React Native, Node.
- [`NordSecurity/uniffi-bindgen-go`](https://github.com/NordSecurity/uniffi-bindgen-go) and [`NordSecurity/uniffi-bindgen-cs`](https://github.com/NordSecurity/uniffi-bindgen-cs) — the corporate-backed third-party bindgens that change the per-host tooling math.
- [NAPI-RS](https://napi.rs/) — Node binding (kept).
- [Mozilla `application-services`](https://github.com/mozilla/application-services) — production reference for the UniFFI-everywhere pattern, ships in Firefox iOS/Android.
- [`tree-sitter`](https://tree-sitter.github.io/) — discussed in Background as the canonical alternative we're explicitly *not* adopting and why.

## Sibling RFCs

The original draft of this RFC noted "RFC 0002 — `moonproof-codegen`" as the provisional next RFC. Numbering has since been assigned:

- **RFC 0002** is now CLI environment + wallet management.
- **RFC 0003** is the dapp framework (the `MoonproofClient` SDK this RFC binds).
- **RFC 0004** is `moonproof-codegen` — per-contract typed bindings consuming `runtime-ir.json` (the patched compactc fork's canonical IR) plus the FFI surface this RFC ships. RFC 0004's typed clients are sugar over this RFC's `deploy_from_ir(...)` primitive.

This RFC's shipping order is independent of all three siblings: each Rust crate it binds (runtime, runtime-ir, wallet, prover, indexer-client, node-client, keystore) ships when ready and the bindings follow.
