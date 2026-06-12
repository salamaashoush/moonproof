# Handover — current state

> **Read [RULES.md](RULES.md) and [VISION.md](VISION.md) first.** RULES are non-negotiable. VISION is the big picture. This file is the live "where are we right now" snapshot — updated continuously during a session, finalized at session end.

**Last updated**: 2026-06-14 — framework consolidation landed (61b7f60..e493530): the two uniffi crates merged into `crates/ffi` (one `moonproof` module per host language), codegen runs through a language-neutral `BindingModel` with `[host.<lang>]` type tables, numerics are lossless and uniform across hosts, Ruby is unblocked (with_foreign traits + blocking IrExecutable variants), the cross-binding scenario suite drives the codegen-emitted counter facade in python/kotlin/swift/go/ruby, and `scripts/check-surface-parity.py` gates napi↔uniffi API drift as the first `test-bindings.sh` step. Midnight deps on ledger-8 @ 02716c2c; compactc fork merged with upstream at 0.31.106 (new fork release + `DEFAULT_FORK_VERSION` bump still pending).

## Earlier session — runtime-ffi end-to-end across all 6 host languages

`a99df5f..HEAD` on `main`:

- `5e81f6e switch Witnesses to with_foreign trait export so ruby bindgen accepts it` — UniFFI 0.31's Ruby bindgen rejects `callback_interface` metadata; the broader `#[uniffi::export(with_foreign)]` form is accepted. Cascade: every `Box<dyn Witnesses>` swapped to `Arc<dyn Witnesses>` (with_foreign lifts via Arc, not Box). Ruby gemspec + `bundles/runtime-ffi/ruby/lib/` shipped; the bindgen output's `ffi_lib` patched to load the bundled cdylib via `File.expand_path` so no `LD_LIBRARY_PATH` needed. Templates: ruby `Gemfile.tmpl` resolves `gem "moonproof", git: '{{moonproof_repo}}', glob: 'bindings/ffi/ruby/*.gemspec'`.
- `f9c6b2f re-export moonproof_runtime_ir as moonproof_runtime::runtime_ir` — codegen-emitted Rust counter / mint / vault / registry referenced `::moonproof_runtime_ir::*` paths but the rust scaffold's Cargo.toml only depends on `moonproof-runtime`. Added `pub use moonproof_runtime_ir as runtime_ir;` to `crates/runtime/src/lib.rs` (mirrors the existing `pub use hex;` pattern); rust codegen now emits `::moonproof_runtime::runtime_ir::*`.
- `a99df5f unblock C# binding via salamaashoush/uniffi-bindgen-cs fork` — NordSecurity caps at UniFFI 0.29.4. Forked to `salamaashoush/uniffi-bindgen-cs#uniffi-0.31` based on jmbryan4's PR #163. Two template fixes on top: (a) sequence allocation `new T[(length)]` is a syntax error when T = `byte[]`; switched to `(T[])Array.CreateInstance(typeof(T), length)`. (b) Default `access_modifier` from `internal` → `public` so the binding crosses assembly boundaries. `mise run setup-bindgens` installs from the fork. C# template uses MSBuild's `MoonproofHome` property defaulting to `../moonproof`; `<ProjectReference>` to the binding csproj.
- `422adfb map u128 Counter to lang-native bigint, not truncating fixed-width` — UniFFI 0.31's FFI tops at u64; Counter (u128 in Rust) roundtrips through a decimal `String`. Each lang's typed `CounterLedger` field is now arbitrary-precision: Kotlin `java.math.BigInteger`, Swift `UInt128` (Swift 6 stdlib), Go `*math/big.Int`, C# `System.Numerics.BigInteger`. Python (`int`) + Ruby (`Integer`) already arbitrary-precision. Plus several scaffold fixes: Kotlin codegen had stale `moonproof.runtime.X` refs (sweep to `uniffi.moonproof.X`); Kotlin scaffold's Main.kt now uses `{{name_snake}}.contracts.counter` so it matches the codegen-derived package; Swift `Package.swift` linkerSettings resolved relative to consumer cwd (silently linking nothing) — now uses absolute path computed from `#file`.

### End-to-end verification (all 6 langs)

```
counter-python  $ python main.py            → hello from counter-python — typed client for "counter" / provable circuits: increment
counter-kotlin  $ gradle run                → ✓
counter-swift   $ swift run                 → ✓
counter-go      $ go run .                  → ✓
counter-csharp  $ dotnet run                → ✓
counter-ruby    $ bundle exec ruby main.rb  → ✓
```

Toolchains installed via mise (`go 1.23.12, dotnet 8.0.420, java temurin-21, kotlin 2.0.21, ruby 3.3.11, swift 6.1.3, gradle latest`). Swift on Arch needs the `~/.local/lib/swift-shims/{libncurses.so.6,libxml2.so.2}` shim (mise.toml comments document the libncurses one; libxml2 is the same pattern).

## Earlier this session — runtime-ffi binding distribution

`0c7734a..5b4b14c` on `main`:

- `d2ce9c9 fix host-lang codegen imports to match uniffi-bindgen package paths` — Kotlin imports now point at `uniffi.moonproof.X` (was the placeholder `moonproof.runtime.X`); Go uses `runtimeffi "github.com/salamaashoush/moonproof/bindings/ffi/go/runtimeffi"`; C# uses `using uniffi.moonproof;`. Snapshots regenerated for the 12 affected fixtures × langs.
- `eaf5c27 add committed runtime-ffi bindings for python/kotlin/swift/go (linux-x86_64)` — full bindgen output checked in under `bindings/ffi/<lang>/` with the linux-x86_64 cdylib alongside. Python: `pyproject.toml` + `moonproof/{__init__.py,_native.py,libmoonproof_ffi.so}`; Kotlin: standalone Gradle library project + `NativeLibraryLoader.kt` + JAR resource cdylib + patched `findLibraryName`; Swift: `Package.swift` with two-target layout (C target carries modulemap+header+.so via `linkerSettings.unsafeFlags(["-L<path>", "-Wl,-rpath,<path>"])`; Swift target wraps it); Go: `go.mod` + `runtimeffi/{runtimeffi.go,runtimeffi.h,cgo.go,libmoonproof_ffi.so}` where `cgo.go` carries `#cgo LDFLAGS: -L${SRCDIR} -lmoonproof -Wl,-rpath,${SRCDIR}` so the binding is self-contained without LD_LIBRARY_PATH or post-clone shell steps. Ruby + C# are intentionally empty (READMEs document the upstream bindgen gaps that block them; skipped by `scripts/generate-ffi-packages.sh`).
- `42f3dc1 wire scaffold templates to consume runtime-ffi binding packages` — Python pyproject.toml.tmpl pulls via `git+{{moonproof_repo}}@{{moonproof_ref}}#subdirectory=bindings/ffi/python` and declares `[tool.setuptools] py-modules = []` so `pip install -e .` accepts the multi-top-level dapp dir. Kotlin settings.gradle.kts.tmpl declares a composite build keyed on `MOONPROOF_HOME` env var (default `../moonproof`); build.gradle.kts.tmpl `implementation("io.moonproof:runtime-ffi")` resolves through the composite. Swift `.package(path: "$MOONPROOF_HOME/bindings/ffi/swift")` with the same env-var convention. Go `require github.com/salamaashoush/moonproof/bindings/ffi/go v0.1.0` + commented `replace` directive for local-mode. Ruby + C# manifests carry inline TODO blocks pointing at the bindgen gaps.

### End-to-end verification

```
$ moonproof init counter-python --language python --offline
$ cd counter-python
$ moonproof codegen --lang python
$ python -m venv .venv && source .venv/bin/activate
$ pip install -e .
$ python main.py
hello from counter-python — typed client for "counter"
provable circuits: increment
```

Pip resolves `moonproof @ git+ssh://git@github.com/salamaashoush/moonproof.git@main#subdirectory=bindings/ffi/python` against the user's ssh agent (the repo is private). Bundled cdylib loads via the UniFFI-emitted loader's `os.path.join(os.path.dirname(__file__), libname)` — no LD_LIBRARY_PATH needed.

### Pending / future work

- **Cross-platform cdylibs**: `scripts/generate-ffi-packages.sh` only emits linux-x86_64. Other targets need a cross-build matrix that drops one .so/.dylib/.dll per platform under each binding's bundle path (Python `package_data`, Kotlin `src/main/resources/<os-arch>/`, Swift `Sources/moonproofFFI/lib/`, Go `runtimeffi/`, C# `runtimes/<rid>/native/`, Ruby `lib/moonproof/`).
- **Per-language emit-compile gates** (`crates/codegen/tests/emit_compiles_{python,kotlin,swift,csharp,go,ruby}.rs`) need updating to use the real bindgen output (bindings/ffi/<lang>/) instead of hand-rolled stub files. Currently the gates skip when the toolchain is missing; with mise toolchains installed they should drive the full real binding.
- **`bindings/<lang>/` (sdk-ffi)**: still on the regen-on-build pattern; eventually the sdk-ffi bindings should follow the same in-tree-committed shape so user dapps can wire the lifecycle/contract layer through git+ssh too.
- **Stale TS/JS emit cleanup**: When a user runs `moonproof codegen --lang typescript` then `--lang swift` in the same project, leftover `index.{js,d.ts,js.map}` files litter `managed/<name>/contract/`. SwiftPM's `sources` listing now names `counter.swift` explicitly to dodge the issue, but a proper fix is per-lang subdirs (`managed/<name>/contract/<lang>/`) or a `moonproof clean` pass that drops other-lang output before emitting.

## Earlier work — three load-bearing cleanups

`332792a..0c7734a` on `main`:

- **Eliminated runtime JSON roundtrip on the FFI seam.** Every emitted ledger reader on Python / Kotlin / Swift / C# / Go / Ruby / TS used to inline a `descriptor_json` literal that `ContractStateHandle.read_*_field` parsed back into `TypeDescriptor` per call. Now the executable's parsed-once `Vec<Storage>` rides through an opaque `LedgerSchemasHandle` Object exposed by `IrExecutable.ledger_schemas()`. New constructor `ContractStateHandle::from_bytes_with_schemas(bytes, schemas)` (UniFFI + napi + wasm) stashes the schemas; `read_cell_field(idx)` / `read_map_field(idx)` / `read_set_field(idx)` / `read_list_field(idx)` drop the descriptor-JSON arg and dispatch via the bound schemas. Counter / merkle reads stay schema-independent. `ledger()` is now a method on the codegen-emitted `Contract` class (was a free fn) so it closes over `self._executable.ledger_schemas()`. Rust emit unchanged — it already did this via `executable.ledger_schema(idx)`.
- **Unified type names.** `MerkleTreeSnapshot` / `HistoricMerkleTreeSnapshot` (in `moonproof_runtime::ledger`) are now the single canonical names. Dropped the structurally-identical `CompactMerkleTreeView` / `CompactHistoricMerkleTreeView` from `runtime/compact_types.rs` + `runtime-ffi/compact_types.rs` + `packages/runtime/src/{napi,wasm}/compact_types.rs`. Rust codegen emits `ledger::MerkleTreeSnapshot` directly. Also dropped the dead `CompactMap` / `CompactSet` / `CompactList` records from runtime-ffi + napi (`read_map/set/list_field` returned `Vec<MapEntry>` / `Vec<RuntimeValue>` directly, never the erased records). Generic Rust `CompactMap<K,V>` / `CompactSet<T>` / `CompactList<T>` in `runtime/compact_types.rs` stay (rust codegen target).
- **Per-language emit compile gates.** New `crates/codegen/tests/emit_compiles_{python,ruby,go,kotlin,swift,csharp}.rs` — 24 new `#[ignore]`-gated tests (4 fixtures × 6 languages). Each gate emits, drops the source into a scratch dir, and runs the language's syntax/typecheck command (`python3 -m py_compile`, `ruby -c`, `go vet`, `kotlinc`, `swiftc -typecheck`, `dotnet build`). Static-typed gates ship with hand-rolled stub files declaring the `moonproof` surface (real surface is uniffi-bindgen output; stubs match signatures so the type-check is meaningful). Each gate skips gracefully when its toolchain is missing — Python verified locally (4/4 pass), the rest skip cleanly until CI installs toolchains.

Workspace tests: **1077 lib** (was 1078; the obsolete `historic_check_root_walks_window` dropped with `CompactHistoricMerkleTreeView`). **68 codegen tests** = 32 golden snapshots + 9 lib + 3 ts emit + 4 rust emit + 24 new per-language emit gates (24 ignored) + 1 dump (ignored) + 1 doctest (ignored). Default `cargo test -p moonproof-codegen` runs the non-ignored 44; `--ignored` runs the 28 emit-compile gates. Snapshots regenerated for every emitter; verified no `descriptor_json` / `type-name` literals remain anywhere in the emit output.

UniFFI runtime/sdk split + multi-language codegen — landed:

- `83318b4 feat(runtime-ffi): new UniFFI cdylib mirroring @moonproof/runtime` — new crate `crates/ffi` (cdylib + staticlib + rlib, lib name `moonproof`) mirrors `@moonproof/runtime` 1:1. Modules: `ir_executable` (sync ctor + async `initialize`/`execute_circuit`), `runtime_ir` (`RuntimeIrHandle` introspection), `contract_state` (`ContractStateHandle` + per-field readers — Counter/Cell/Map/Set/List/MerkleTree/HistoricMerkleTree), `runtime_value` (`RuntimeValue` enum), `witnesses` (callback iface), `walker`/`ledger`/`compact_types`/`zswap_local`/`state`/`runtime_state`/`types`. 4 round-trip property tests for `RuntimeValue`.
- `4b55cc8 rename crate: ffi-uniffi → sdk-ffi, lib name moonproof_ffi → moonproof` — 102 files.
- `afd8b1a docs(handover)` — interim status.
- `fffaf72 rename runtime-ffi types: drop Ffi prefix to match napi naming` — `FfiRuntimeValue` → `RuntimeValue`, `FfiRuntimeValueEntry` → `RuntimeValueEntry`, `FfiRuntimeValueError` → `RuntimeValueError`, `ffi_to_runtime_value` → `into_ir_value`, `RuntimeFfiError` → `RuntimeError`. Internal IR enum imported `as IrValue` to disambiguate.
- `39c64e0 rework sdk-ffi modules: drop runtime duplicates, add lifecycle pipeline` — drop `runtime_value.rs` + `runtime_ir_introspection.rs` (now in runtime-ffi). Module rename: `runtime.rs` → `types.rs`, `runtime_builtin_providers` → `builtin_providers`, `runtime_entry_points` → `contract` (rewritten), `runtime_maintenance` → `maintenance`, `runtime_providers` → `providers`, `runtime_state` → `state_fold`. New `contract.rs` lifecycle pipeline mirrors `packages/node-contracts/src/contract.rs`: `CompiledContract` (sync ctor) + `DeployedContract` (single Object collapsing Deployed/Found enum with is_deployed/is_joined discriminants + Optional getters) + `ContractCalls` (async staged: call / build_unproven / prove / balance / submit / wait_for_finalization / submit_and_wait) + `compile_contract` / `deploy_contract` / `find_deployed_contract` free fns. Reuses runtime-ffi's `WitnessesAdapter` to bridge the FFI callback to `moonproof_runtime::Witnesses`. UniFFI 0.31's `#[derive(uniffi::Record/Enum/Object)]` already emits generic `impl<UT> FfiConverter<UT>` impls so the cross-crate types bind into both cdylibs without explicit `use_remote_type!` — host-language bindings get a single shared class per type.
- `782722a feat(sdk-ffi): chain_state.rs query helpers` — `query_full` / `query_public` / `query_with_private_state`. Mirrors `packages/node-contracts/src/chain_state.rs`.
- `7e19978 feat(codegen): emit Contract source for python / kotlin / swift / csharp / go / ruby` — six new emitters under `crates/codegen/src/{python,kotlin,swift,csharp,go,ruby}.rs`. Per-language case conventions (Python snake_case, Kotlin/Swift camelCase, C#/Go PascalCase, Ruby snake_case). Generated code imports `moonproof` only; lifecycle helpers come from sdk-ffi separately. The Python emitter has the full circuit-dispatcher + ledger-reader bodies; the other five emit the matching shape with language-idiomatic syntax (per-circuit dispatchers + `ledger()` body filled in to match Python depth as a follow-up).
- `a5f849f feat(cli): wire moonproof codegen --lang {python,kotlin,swift,csharp,go,ruby}` — drop the bail!() stub. Add Ruby variant to `CodegenLang`.
- `155b0cd test(codegen): golden snapshots for python / kotlin / swift / csharp / go / ruby` — 24 new snapshots = 4 fixtures (counter/mint/vault/registry) × 6 languages. Each scrubs the per-build CBOR base64 line so the snapshot is stable across runs.

Workspace tests at every commit: 1078 lib tests, 44 codegen tests (8 original + 24 new host-lang snapshots + 4 ts_emit_compiles + 4 emitted_compiles + 4 dump).

Pending — Phase E (full per-language `uniffi-bindgen --library` smoke + per-language emit-and-compile gates) and Phase F (example dapps × 6 langs) remain. Both are blocked on the same consumer-side providers wiring that gates `packages/node-contracts/__test__/lifecycle.test.ts` (commented-out body). The architectural skeleton is fully in place — every host language can run `moonproof codegen --lang <lang>` today and get a Contract source file pointing at `moonproof`.

Open follow-ups:
- Fill in the full circuit-dispatcher + ledger-reader bodies for Kotlin / Swift / C# / Go / Ruby (currently emit the structural shape with TODO bodies; Python has the full implementation as the template).
- Per-language emit-and-compile gates (`emit_compiles_{py,kt,swift,cs,go,rb}.rs`, each `--ignored`).
- Example dapps under `examples/{python,kotlin,swift,csharp,go,ruby}-counter/` once the lifecycle test scaffold gets a live wiring.

Napi side commits (already shipped):
- `246315e feat(node): napi lifecycle bindings — CompiledContract, DeployedContract, ContractCalls staged methods, chain-state query helpers`
- `94b1361 feat(codegen/ts): expose runtimeIrCborBytes + witnessesCallback as readonly fields on emitted Contract`
- `f2e2cfd test(node): live-gated lifecycle smoke for CompiledContract → deploy → call → read`
- `315d87c chore: rename crates/host → crates/contracts; packages/node → packages/node-contracts`

`@moonproof/node-contracts` exposes `CompiledContract` (sync ctor) + `DeployedContract` (single class with `isDeployed` / `isJoined` discriminants + Optional getters for deploy-only fields) + `ContractCalls` staged pipeline. The two-step API (sync construction + async lifecycle) was forced by napi-rs: `Function<'_>` is `!Send` so it can't ride into an async future, but a class wrapping the already-converted threadsafe-fn adapter is Send-friendly. UniFFI doesn't have the same constraint — `Box<dyn Witnesses>` is Send + Sync — but the same two-step shape is mirrored in runtime-ffi for consistency across host families. Codegen-emitted `Contract<PS, W>` exposes `runtimeIrCborBytes` + `witnessesCallback` as readonly fields the lifecycle helpers consume structurally.

Workspace tests: 1078 passing (matches the floor — runtime-ffi adds 4 round-trip tests on top of the existing 1078).

**Pending — next**: Phase B.2 (drop the now-redundant runtime modules from `crates/ffi`, add `contract.rs` + `chain_state.rs` lifecycle modules wiring through `runtime-ffi.Witnesses` via `use_remote_type!`). Then Phase C — emitters for Python / Kotlin / Swift / C# / Go / Ruby. See **"Pending — UniFFI runtime/sdk split + multi-language codegen"** below.

## Recent committed history (this session)

```
5ea667d refactor(host): IndexMap-backed maintenance interfaces; clean stale docs + dead anchor
7f0fd1c refactor(host): rename get_states module → chain_state; fold query_full helper in; drop dead query.rs stub
91b36b9 refactor(host): replace seven async read_*_atoms with one query_contract_state_full
613a78f refactor(host): drop MaintenanceDefaults bundle slot; require MaintenanceOptions per call
a0c97ca feat(host): staged builder methods on ContractCalls — build_unproven/prove/balance/submit
0924f28 refactor(host): trim unused deploy-tx shapes; merge *PrivateDataFull into *PrivateData
e8785f0 refactor(host): consolidate options structs into DeployOptions + BuildCallOptions
530cc7c refactor(host): drop dead PS,R generic parameters; pin private state to RuntimeValue
39b5d9a refactor(host): collapse Contract handle into one enum, rename CircuitCallTx
```

## Host crate audit + refactor — outcomes

The audit findings (still preserved below in **"Audit results (Phase A output, 2026-05-08)"** for context) translated into nine logical commits:

### Public API shape changes

- **`Contract<W>` enum** replaces `DeployedContract<W>` + `FoundContract<W>`. Two variants: `Deployed { … }` carries the full deploy-time payload (initial private state, initial zswap local state, unproven tx, new shielded coins) on top of the shared fields; `Found { … }` carries only what the on-chain state + locally-stored signing key can re-derive. Shared accessors (`contract_address`, `initial_contract_state`, `signing_key`, `finalized_deploy_tx`, `calls`, `circuit_maintenance_tx`, `contract_maintenance_tx`) work on both. Deploy-only fields require `if let Contract::Deployed { … } = …`. `is_deployed()` / `is_found()` discriminants for quick branching. `find_deployed_contract` no longer synthesizes fake `FinalizedDeployTxData` placeholders.
- **`crates/host/src/contract.rs`** is the single home for `Contract` + `deploy_contract` + `find_deployed_contract` + `verify_contract_state` + `verifier_keys_equal`. The old `deploy_contract.rs` and `find_deployed_contract.rs` modules are gone.
- **`ContractCalls<W>`** (renamed from `CircuitCallTx<W>`) is the per-contract call dispatcher. Lives on `Contract<W>::calls()`. Method surface:
  - `Contract::call(rng, circuit_id, args, options)` — one-shot forwarder onto `calls()`.
  - `ContractCalls::call(rng, circuit_id, args, options)` — one-shot.
  - `ContractCalls::call_with_optional_scope(rng, circuit_id, args, options, tx_ctx)` — same, with scoped-tx optional.
  - `ContractCalls::build_unproven(rng, circuit_id, args, options)` → `UnsubmittedCallTxData`. Stage 1.
  - `ContractCalls::prove(unproven: UnprovenTx)` → `ProvenTx`. Stage 2.
  - `ContractCalls::balance(proven: ProvenTx, ttl_ms: Option<i64>)` → `FinalizedTx`. Stage 3.
  - `ContractCalls::submit(tx: FinalizedTx)` → `TransactionId`. Fire-and-forget.
  - `ContractCalls::wait_for_finalization(tx_id)` → `FinalizedTxData`.
  - `ContractCalls::submit_and_wait(tx)` → `FinalizedTxData`. Convenience.
  - `circuit_id: impl Into<CircuitId>` everywhere — accepts `&str` / `String` / `CircuitId` / `&CircuitId`.
- **`DeployOptions`** (renamed from `UnprovenDeployTxOptions`, replaces `DeployContractOptions` + `SubmitDeployTxOptions`). One struct for `deploy_contract`, `create_unproven_deploy_tx`, `submit_deploy_tx`. `signing_key: Option<SigningKey>` (sampled fresh from RNG when `None`); `persistent_state: Option<(PrivateStateId, Vec<u8>)>` rides on it.
- **`BuildCallOptions`** (renamed from `UnprovenCallTxOptions`, replaces `SubmitCallTxOptions`). Carries the former middle-layer's `serialize_next_private_state` + `pre_submit` fields directly. `submit_call_tx` extracts those before forwarding to `create_unproven_call_tx`.
- **`CallOptions`** stays as the per-call subset bound to `ContractCalls<W>` (no `contract_address`, `circuit_id`, or `args` — those come from the dispatcher). `ContractCalls::call_with_optional_scope` lifts it into `BuildCallOptions` internally.
- **`<PS, R>` generics dropped** across `tx_model`, `types`, `submit_call_tx`, `transaction`, `tx_interfaces`. Every shape pins to `RuntimeValue` directly. Dead `where T: Clone + Send + Sync + 'static` clauses (~40) are gone.
- **`tx_model.rs` shape trim**: 7 deploy-tx shapes → 4. Dropped `UnsubmittedDeployTxDataBase`, `FinalizedDeployTxDataBase`, the partial `UnsubmittedDeployTxPrivateData`. The full-payload `UnsubmittedDeployTxPrivateDataFull` renamed to `UnsubmittedDeployTxPrivateData` (no `Full` suffix needed since the partial form is gone).
- **`MaintenanceDefaults` removed**. `CircuitMaintenanceTx::{insert_verifier_key, remove_verifier_key}` and `ContractMaintenanceTx::replace_authority` now take `MaintenanceOptions` directly (non-Optional). The bundle-level `Arc<dyn Fn() -> Timestamp + Send + Sync>` fallback didn't translate cleanly across an FFI seam and was asymmetrically honoured (only the wrapper methods consulted it; the bare `submit_*` entry points didn't).
- **`query_full(providers, address)`** in `crates/host/src/chain_state.rs` (renamed from `get_states.rs`) replaces the seven async `read_*_atoms` slicers. Callers fetch `ContractState` once and project synchronously via `runtime::ledger::field_at` + `runtime::ledger::counter_atoms` / `cell_atoms` / `map_entries` / etc.
- **`chain_state.rs` companions**: `query_public(public_data, address)` and `query_with_private_state(public_data, private_state, address, psi)` (renamed from `get_public_states` / `get_states`). Consistent `query_*` prefix; `get_*` was non-idiomatic.
- **`CircuitMaintenanceTxInterfaces` is now `IndexMap<CircuitId, CircuitMaintenanceTx>`** — preserves insertion order (the contract's `register-operations` list) and lifts `get(circuit_id)` from O(n) to O(1).

### Decisions deferred (audit acknowledged but not pursued)

- **`executable: impl Into<Arc<IrExecutable<W>>>`** (audit C2). Rejected after attempting — `&Arc<T>` doesn't `Into<Arc<T>>` by default and the orphan rule blocks adding `From<&Arc<T>>` from outside the std crate. Caller-side `.clone()` stays the convention. Codegen-emitted `Counter::executable() -> &Arc<IrExecutable<W>>` could be changed to return `Arc<...>` (cloning internally) in a later codegen-side pass if the call-site ergonomics matter enough.
- **Scoped transaction split** (audit D1). `with_contract_scoped_transaction` + `submit_call_tx`'s `tx_ctx: Option<&Arc<TransactionContextImpl>>` last arg stays. Single test consumer; revisit only when a real JS / napi consumer needs it.

## Pending — napi bindings + codegen + rename

Phases C, D, E, F, G stack — each builds on the last.

### Phase C — napi bindings (`packages/node`)

The host API is now clean. `packages/node` (currently host-only providers + tx-phase + maintenance wrappers from a prior session) needs the lifecycle entry points: `deploy_contract`, `find_deployed_contract`, `Contract<W>` accessors, the staged `ContractCalls` methods, the `query_full` / `query_public` helpers, the scoped-tx free fn (deferred unless needed).

Three architectural questions still open from the audit. Initial leans:

- **Q1 — witnesses bridge**: lean **(a) JS callback** — codegen-emitted TS already builds the dispatcher in the `Contract` constructor + exposes it as `witnessesCallback`. Bridging by class identity (b) gains nothing while costing a `WitnessesIn` extractor.
- **Q2 — IR / contract identity acceptance**: lean **(b) structurally-typed `{ runtimeIrCborBytes, witnessesCallback }`**. Generated TS exposes both fields; JS users pass `await deployContract(contract, providers, options)` and TS structural typing matches. Phase D adds the `runtimeIrCborBytes` (decoded once from `RUNTIME_IR_CBOR_BASE64`) + `witnessesCallback` (the dispatcher fn already built in the constructor) as readonly fields on `Contract<PS, W>`.
- **Q3 — `Contract` napi class owns `IrExecutable`**: **yes** — needed for subsequent `.call(...)` invocations. Internal ownership; JS side sees just the contract handle.

Files of note for Phase C:
```
crates/host/src/contract.rs                # the Rust API to wrap
crates/host/src/tx_interfaces.rs           # ContractCalls staged methods
crates/host/src/chain_state.rs             # query_full / query_public / query_with_private_state
crates/host/src/transaction.rs             # scoped-tx (defer unless needed)
crates/host/src/submit_call_tx.rs          # CallTxOutcome, PreSubmitTxHook, PrivateStateSerializer
packages/node/src/                         # current napi surface (providers + tx-phase + maintenance)
packages/runtime/src/napi/                 # the *In extractor + RuntimeValue marshaling pattern to reuse
```

### Phase D — codegen TS updates

Once the napi shape is set, update `crates/codegen/src/ts.rs` so the emitted `class Contract<PS, W extends Witnesses<PS>>` exposes the fields the napi lifecycle helpers structurally consume:

```ts
readonly runtimeIrCborBytes: Uint8Array;     // decoded once from RUNTIME_IR_CBOR_BASE64
readonly witnessesCallback: WitnessCallback; // dispatcher fn already built in constructor
```

Refresh snapshots: `INSTA_UPDATE=always cargo test -p moonproof-codegen --test golden`.

### Phase E — codegen Rust updates

Phase B touched `Contract<W>` (the host enum), `DeployOptions`, `BuildCallOptions`, `ContractCalls` rename. The codegen-emitted Rust contract struct (`Counter<W>` etc.) currently exposes `executable() -> &Arc<IrExecutable<W>>` and per-circuit pure-compute methods. **Generated code does not import `moonproof_host`** (memory rule), so the rename storm doesn't propagate into emitted source. Phase E may simply be empty — verify by running `cargo test -p moonproof-codegen --test emitted_compiles -- --ignored` and confirming all four fixtures still build against the current host crate.

### Phase F — end-to-end verify

- `cargo test --workspace --lib` (must stay ≥ 1078; flaky witness-adapters script test under parallel exec is pre-existing, retry once)
- `cargo test -p moonproof-codegen --test emitted_compiles -- --ignored` (Rust emit-and-compile, 4/4)
- `cargo test -p moonproof-codegen --test ts_emit_compiles -- --ignored` (TS emit-and-tsc, 4/4)
- `cd packages/runtime && bun test` (6/6)
- `cd packages/node && bun run build` (napi build clean)
- New `packages/node/__test__/lifecycle.test.ts` — drives a generated counter through deploy → call → read end-to-end against `moonproof dev` harness (gated `if (!process.env.MOONPROOF_LIVE) return;`).

### Phase G — crate + package rename

After Phases C–F land and stabilize:

- **Rust**: `crates/host/` → `crates/contracts/`. Cargo package `moonproof-host` → `moonproof-contracts`. Module path `moonproof_host::*` → `moonproof_contracts::*`. ~63 files touch (Cargo.toml workspace member, every consumer's `use` line + Cargo.toml dep, doc comments).
- **JS**: `packages/node/` → `packages/node-contracts/`. Workspace name `@moonproof/node-contracts` → `@moonproof/node-contracts`. The napi cdylib crate name `moonproof-node-bindings` could rename to `moonproof-node-contracts-bindings` for consistency or stay (it's an implementation detail; the JS package name is the surface). Workspace `package.json` `workspaces` array + every reference in READMEs / `packages/sdk/src/local-provider.ts` / `CLAUDE.md` / per-package READMEs.

Naming rationale: the host crate doesn't host much beyond the contract pipeline these days (providers + lifecycle + tx phases + sync). "Contracts" reflects what the crate is actually for — driving deploy / call / maintenance against a deployed contract. The "host" name was always vague.

Do this last because every commit between now and then would otherwise need to touch the rename diff, and the rename's mechanical width doesn't compose well with logical refactor commits.

## Latest — TS codegen rewrite + dual-backend `@moonproof/runtime`

### Test status

| Suite | Result |
|---|---|
| `cargo test --workspace --lib` | **1081 passing, 0 failed** |
| `cargo test -p moonproof-codegen` | 9 unit + 3 dump + 8 golden snapshot tests pass |
| `cargo test -p moonproof-codegen --test emitted_compiles -- --ignored` | 4/4 fixtures (Rust) |
| `cargo test -p moonproof-codegen --test ts_emit_compiles -- --ignored` | 4/4 fixtures (TS via real `tsc --noEmit`) |
| `cd packages/runtime && bun test` | 6/6 (5 napi smoke + 1 generated-contract) |

### `@moonproof/runtime` shape

Mirrors `crates/runtime/src/lib.rs` 1:1 — every public item exposed via napi + wasm. Same JS-visible class names, methods camelCased identically (`#[napi]` + `#[wasm_bindgen(js_name = ...)]`).

- `IrExecutable` — `fromCborSlice` / `fromPath` / `setVerifierKeys` / `provableCircuitIds` / `circuitNames` / `witnessNames` / `ledgerFieldNames` / `initialize` / `executeCircuit`
- `ContractStateHandle` — `fromHex` / `fromBytes` / `toHex` / `toBytes` + sync ledger readers (`readCounterField` / `readCellField` / `readMapField` / `readSetField` / `readListField` / `readMerkleTreeField` / `readHistoricMerkleTreeField` / `projectFieldAsRuntimeValue`)
- `RuntimeIrHandle` — IR introspection (`compilerVersion` / `circuitNames` / `circuitSignatures` / `witnessSignatures` / `nativeSignatures` / `ledgerFields` / `descriptorEntries` / `descriptorByName` / `constructorJson` / `constructorArguments`)
- `Witnesses` — JS sync callback bridge (`new Witnesses(({ witnessName, args, privateState }) => { observed, nextPrivateState })`)
- `StateValueHandle` — opaque `StateValue<InMemoryDB>` wrapper (`kind()` discriminant + `as*` family)
- `ContractRuntimeState` — indexer-driven state holder with `applyObserved`
- `walker.*` free fns — `walkCounter` / `walkCell` / `walkSet` / `walkList` / `walkMerkleTree` / `walkHistoricMerkleTree` + `encodeLiteral` / `encodeDefault` / `encodeUint` / `encodeField` / `encodeBytes` / `encodeBool` + `decodeAlignedValueFull` / `atomBufferToAligned` / `jsonAsU128`
- `ledger.*` free fns — `fieldAt` / `projectAtomsAsJson`
- `state.*` free fns — `decodeContractStateHex` / `encodeContractStateHex` / `addressToHex` / `contractAddressToHex` / `decodeContractAddress`
- `compact_types.*` records — `CompactMap` / `CompactSet` / `CompactList` / `CompactMerkleTreeView` / `CompactHistoricMerkleTreeView` / `JubjubPoint` / `MerkleTreeDigest` / `MerkleTreePathEntry` / `MerkleTreePath` / `Compact{ZswapCoinPublicKey,ContractAddress,ShieldedCoinInfo,Recipient,ShieldedCoinRecipient}`
- `zswap_local.*` — `emptyCompactZswapLocalState` + `CompactZswapLocalStateData` / `CompactZswapOutputData` records
- `RuntimeValue` type alias — injected via `dts-header.d.ts` so napi auto-emit references resolve

### Binary sizes (release profile + `wasm-opt -Oz`)

| Artifact | Raw | Stripped | gzip -9 |
|---|---|---|---|
| napi `.so` | 11 MB → **2.8 MB** (-74 %) | (auto) | **1.1 MB** |
| wasm | 6.4 MB → **1.7 MB** (-73 %) | (auto) | **532 KB** |

See `docs/BINARY_SIZE.md` for the full breakdown, the workspace `[profile.release]` config (`lto = "fat"` + `codegen-units = 1` + `opt-level = "z"` + `strip = "symbols"` + `panic = "abort"`), companion `[profile.release-fast]` for benches, and reproduction commands.

### TS codegen (rewritten)

`crates/codegen/src/ts.rs` emits a single `<name>.ts` file matching upstream compactc shape exactly:

- `class Contract<PS, W extends Witnesses<PS>>` with `witnesses` / `circuits` / `impureCircuits` / `provableCircuits` fields + async `initialState(ctx)` method
- free `function ledger(state): Ledger` with one sync getter per ledger field (decoded native-side via `ContractStateHandle.read*Field`)
- `pureCircuits` const + `contractReferenceLocations` const
- type aliases `Witnesses<PS>` / `Circuits<PS>` / `ImpureCircuits<PS>` / `ProvableCircuits<PS>` / `PureCircuits` / `Ledger` / `CircuitContext<PS>` / `CircuitResults<PS, R>` / `ConstructorContext<PS>` / `ConstructorResult<PS>`
- inlined runtime-ir CBOR (base64) so generated source is self-contained — no sibling files, no bundler config needed

Generated source imports ONLY from `@moonproof/runtime`. Lifecycle (deploy / find / call / submit) lives in `@moonproof/sdk` + `@moonproof/node-contracts` and is invoked separately against `contract.rawExecutable`.

Divergence from upstream: `circuits.<name>(ctx)` returns `Promise<CircuitResults<PS, R>>` (async). Upstream is sync because its bodies inline VM instructions; ours dispatch through `IrExecutable.executeCircuit` which awaits the witness callback so the JS contract is identical between napi (tokio thread-hop) and wasm (single-threaded sync).

Snapshots: `crates/codegen/tests/snapshots/{counter,mint,vault,registry}_{rs,ts}.snap` (8 total — 4 Rust + 4 TS). Refresh via `INSTA_UPDATE=always cargo test -p moonproof-codegen --test golden`.

### End-to-end smoke (`packages/runtime/__test__/`)

- `runtime.test.ts` — 5 napi tests covering `RuntimeIrHandle.fromCbor`, `IrExecutable.{fromCborSlice,initialize,executeCircuit}`, `ContractStateHandle.{fromHex,fromBytes,readCounterField,toHex,toBytes}` round-trips
- `generated-contract.test.ts` — drives the codegen-emitted counter `Contract<PS, W>` end-to-end: `new Contract(witnesses)` → `initialState()` → `ledger(state).round === 0n` → `circuits.increment()` → `ledger(nextState).round === 1n`

### Dual-backend resolution

`packages/runtime/package.json` exports map:

| Resolution | Picks | Loads |
|---|---|---|
| TypeScript | `types` → `./index.d.ts` | napi types (canonical, strictest) |
| Bundlers (esbuild/vite/rollup/webpack) | `browser.default` → `./browser.js` | re-exports `./wasm/*.js` |
| Node ESM (`import`) | `./index.mjs` | `.node` per platform via `optionalDependencies` |
| Node CJS (`require`) | `./index.js` | `.node` per platform |
| Force wasm in any env | `@moonproof/runtime/wasm` | `./wasm/*.js` |

Same TypeScript surface either way — class names + method names + record fields all match. Generated TS code runs on either backend without modification.

See `packages/runtime/README.md` for the full dual-backend rundown.

### Cleanup

- `packages/codegen-ts-rt/` deleted — subsumed by `ContractStateHandle.read*Field` typed decoders + `compact_types.*` records exposed from `@moonproof/runtime`
- `crates/codegen/src/ts_atom_walker.rs` deleted — atom walking happens native-side now
- `packages/runtime` napi types renamed `NapiRuntimeValue` → `RuntimeValue` for cleaner JS API
- All napi `Buffer` types switched to `Uint8Array` so generated TS works on both Node and browsers without per-platform casts
- All `@moonproof/node-contracts` / `@moonproof/codegen-ts-rt` references purged from doc comments
- Workspace `package.json` `workspaces` updated (`packages/runtime`, `packages/node` added; stale entries removed)

### Recent committed history

```
b4bbfdc refactor(codegen/rust): emit pure-compute Contract — match upstream compactc TS shape
cb1f4db fix(codegen/rust): emit moonproof-host paths for moved lifecycle types
778fe45 chore(packages/node): rename native-runtime to node, drop wasi-browser path
384e47f feat(packages/runtime): scaffold @moonproof/runtime with napi + wasm-bindgen dual-cdylib
031d0bf refactor: split runtime crate into wasm-friendly core + host orchestration
```

The TS codegen rewrite + dual-backend wiring + size optimizations + cleanup described above are uncommitted; commit at session boundary when the user gives the green light.

## Pending — host crate audit + node bindings

> **Sequencing matters**: audit + refactor `moonproof-host` BEFORE writing the napi bindings. The bindings are a thin shell over the host crate; if the host shape is awkward, the bindings inherit that awkwardness and ossify it across an FFI seam where breaking changes are expensive. Get the Rust API right first — let codegen-emitted Rust contracts use it directly via `cargo` (they already depend on `moonproof-host` via the `templates/rust/counter` scaffold) — and the napi bindings collapse to mechanical 1:1 wrappers.

### Background — the three layers and their integration points

```
┌─────────────────────────────────────────────────────────────────────┐
│ Generated user code (`crates/codegen` output)                       │
│   Rust:  Counter<W>::new(witnesses)? → c.executable() → on-chain    │
│   TS:    new Contract(witnesses) → contract.rawExecutable           │
└────────────────────────────────────┬────────────────────────────────┘
                                     │ uses
                ┌────────────────────┴─────────────────┐
                │                                      │
        ┌───────▼──────────┐               ┌───────────▼──────────┐
        │ moonproof_runtime │               │ moonproof_host       │
        │ ─────────────────│               │ ────────────────────│
        │ IrExecutable<W>  │  ←── feeds ── │ deploy_contract      │
        │  ::initialize    │               │ find_deployed_contract│
        │  ::execute_circuit               │ submit_call_tx       │
        │  pure compute    │               │ submit_*_vk_tx       │
        │  off-chain       │               │ ledger_readers::*    │
        │                  │               │ sync::Watcher        │
        │                  │               │ state_fold::*        │
        │                  │               │ providers::*         │
        │ wasm-friendly    │               │ tokio + reqwest +    │
        │ no I/O           │               │ wallet + node-client │
        └──────────────────┘               └──────────────────────┘
                                                       │
                                          exposed via napi as
                                                       ▼
                                          ┌──────────────────────┐
                                          │ @moonproof/node-contracts      │
                                          │ (packages/node)      │
                                          └──────────────────────┘
```

The runtime side is **done** — `@moonproof/runtime` mirrors `moonproof_runtime`'s pub surface 1:1 via napi + wasm-bindgen. Generated TS uses it. The integration point between the two layers is `IrExecutable<W>`: the runtime owns the executor, the host orchestrator threads it through deploy/call/find pipelines.

What's NOT yet figured out: the **host-side ergonomics**. `moonproof-host`'s public API was shaped before the codegen revision and the `@moonproof/runtime` split. It needs an audit pass against the new shape:

- Does `deploy_contract(rng, executable, providers, options)` flow naturally from a generated `Counter<W>::new(witnesses)?` instance?
- Does `find_deployed_contract` need the same arguments?
- Should `DeployedContract<W>` and `FoundContract<W>` collapse to one shape?
- How do scoped tx contexts (`with_contract_scoped_transaction`) interop with codegen-emitted typed circuit calls?
- How do `ledger_readers::read_*_atoms` interop with `ContractStateHandle.readCounterField` (which decodes against an in-memory state) — should the host-side functions return `ContractStateHandle`s + delegate decoding to the runtime layer?
- Is `CircuitCallTx<W>` the right shape, or should the codegen-emitted `Counter<W>` itself expose `.deploy(...)` / `.find(...)` / `.call_<circuit>(...)` methods that wrap the host fns? Upstream compactc's TS does NOT — it keeps the contract pure-compute and lets `@midnight-ntwrk/midnight-js-contracts` orchestrate. Mirroring upstream is the default but worth re-confirming.

### Sequencing for next session

#### Phase A — audit `moonproof-host` (no code changes yet)

1. Read `crates/host/src/lib.rs`'s pub re-exports list. Make a checklist of every entry point (deploy_contract / find_deployed_contract / submit_call_tx / submit_deploy_tx / submit_*_vk_tx / fold_contract_actions / Watcher / TransactionContextImpl / CircuitCallTx / etc.).
2. For each entry point, walk through the call chain end-to-end. Note:
   - What types it accepts (concrete vs generic)
   - What types it returns
   - How a codegen-emitted `Counter<W>` (Rust template) would use it
   - Where the JS side will need to bridge (this informs the napi shape later)
3. Cross-reference with `templates/rust/counter/` — what does the generated `main.rs` / test code currently look like? Does the integration friction surface naturally?
4. Cross-reference with the existing CLI consumer at `crates/cli/src/commands/contract/{deploy,call,read}.rs` — these drive `moonproof-host` from real production code. What's awkward today?
5. Cross-reference with the snapshot of the codegen-emitted Rust source at `crates/codegen/tests/snapshots/counter_rs.snap` — that's the public surface generated code presents.
6. Output: a written audit report (in this file's "Pending" section, NOT a separate doc) listing concrete API issues + proposed fixes ranked by impact.

#### Phase B — refactor `moonproof-host` (only after audit OK'd by user)

Apply the audit findings. Likely directions (do NOT pre-decide; let the audit drive):

- Collapse `DeployedContract<W>` + `FoundContract<W>` → one `DeployedContract<W>` enum or one struct with the union of fields.
- Have `Counter<W>` (codegen-emitted) gain `.deploy(providers, options).await?` / `.find(addr, providers, options).await?` methods, since users overwhelmingly call these in pairs with the contract instance.
- Move `ledger_readers::read_*_atoms` into a wrapper that returns a `ContractStateHandle` (from runtime) instead of raw `AtomBuffer`s, eliminating the JS-side double round-trip.
- Tighten `CallOptions<C>` — currently 4-5 optional fields (current_time, network_id, fee_balancing, initial_private_state, ...). Default everything sensibly + use `bon` builder for the few cases that need explicit overrides.
- Decide whether host-side fns take `Arc<IrExecutable<W>>` or just `IrExecutable<W>` (today: Arc; the codegen wrapper already produces Arc, but maybe `&IrExecutable<W>` would do).
- Rationalize the tx-phase types: `UnprovenTx` / `ProvenTx` / `FinalizedTx` already wrap `Transaction<...>` cleanly per the cross-ecosystem FFI work; check whether `tx_phase::Transaction*` aliases in `tx_model.rs` are redundant.
- Rationalize options structs: `DeployContractOptions` vs `UnprovenDeployTxOptions` vs `SubmitDeployTxOptions` — three layers of options for one path, often duplicating fields. Consolidate.

Workspace tests must stay green at every commit boundary; only the tip needs to build.

#### Phase C — write the napi bindings (`packages/node`)

Now that the Rust API is clean, the napi wrappers are mechanical. For each pub host item:

- Free fn → `#[napi]` free fn
- Class with methods → `#[napi]` struct + `#[napi] impl`
- Generic `<W: Witnesses>` → concrete `<WitnessesAdapter>` where the adapter is a private bridge to a JS callback
- `Arc<IrExecutable<W>>` → accept either CBOR bytes (parse internally) OR an opaque `IrExecutableHandle` napi class (unlikely if cross-binary class identity stays an issue — see open question below)
- `RuntimeValue` ↔ JS native types — needs marshaling helpers (200 lines copied from `packages/runtime/src/napi/runtime_value.rs` OR extracted into a shared lib crate `crates/napi-runtime-value/`)

Three architectural decisions worth deciding upfront:

- **Q1**: How does `@moonproof/node-contracts` accept witnesses?
  - **(a)** A JS callback `(args: { witnessName, args, privateState }) => { observed, nextPrivateState }` — same shape as `@moonproof/runtime`'s `Witnesses`. Zero class-identity issues. Codegen-emitted TS provides the dispatcher.
  - **(b)** Cross-binary `Witnesses` class instance from `@moonproof/runtime`. Needs an `WitnessesIn`-style extractor (pattern in existing `packages/node/src/callbacks.rs::ProvenTxIn`). Tighter ergonomics but more napi-rs internals.
  - **Lean**: (a). Generated TS already has the dispatcher logic and exposes it cleanly.

- **Q2**: How does `@moonproof/node-contracts` accept the IR / contract identity?
  - **(a)** Take `Uint8Array` of runtime-ir.cbor + the witness callback. Construct executable internally. Loses ergonomic pass-through if user already has a `Contract` instance.
  - **(b)** Take a structurally-typed `{ runtimeIrCborBytes, witnessesCallback }` shape. Generated `Contract<PS, W>` exposes both as readonly fields. TS structural typing makes the call site `await deployContract(contract, providers, options)`.
  - **Lean**: (b). Update codegen-emitted Contract<W> to expose `runtimeIrCborBytes` (already encoded as base64 — just decode once) + `witnessesCallback` (the dispatcher from current `Contract` constructor).

- **Q3**: Should `DeployedContract` / `FoundContract` napi class own the `IrExecutable` (and therefore the witness adapter)? Yes — needed for subsequent `.call("circuit", ...)` invocations. Internal ownership; JS side sees just the contract handle.

#### Phase D — codegen-ts updates

Once the napi shape is set, update `crates/codegen/src/ts.rs` to expose the fields `@moonproof/node-contracts`'s lifecycle helpers structurally consume:

```ts
export class Contract<PS, W extends Witnesses<PS>> {
  // existing
  readonly witnesses: W;
  readonly circuits: Circuits<PS>;
  readonly impureCircuits: ImpureCircuits<PS>;
  readonly provableCircuits: ProvableCircuits<PS>;
  // NEW (for deployContract / findDeployedContract from @moonproof/node-contracts)
  readonly runtimeIrCborBytes: Uint8Array;     // decoded once from RUNTIME_IR_CBOR_BASE64
  readonly witnessesCallback: WitnessCallback; // dispatcher fn already built in constructor
}
```

Refresh snapshots: `INSTA_UPDATE=always cargo test -p moonproof-codegen --test golden`.

#### Phase E — codegen-rust updates (if Phase B touched the host API)

If Phase B added methods like `Counter<W>::deploy(...)` / `.find(...)`, mirror them in the Rust codegen emitter at `crates/codegen/src/rust/`. Snapshot tests under `crates/codegen/tests/snapshots/{counter,registry,mint,vault}_rs.snap` will change — refresh.

#### Phase F — verify end-to-end

- `cargo test --workspace --lib` (must stay ≥ 1081)
- `cargo test -p moonproof-codegen --test emitted_compiles -- --ignored` (Rust emit-and-compile, 4/4)
- `cargo test -p moonproof-codegen --test ts_emit_compiles -- --ignored` (TS emit-and-tsc, 4/4)
- `cd packages/runtime && bun test` (6/6)
- `cd packages/node && bun run build` (napi build clean)
- New `packages/node/__test__/lifecycle.test.ts` — drives a generated counter through deploy → call → read end-to-end against `moonproof dev` harness (gated `if (!process.env.MOONPROOF_LIVE) return;`)

### Audit results (Phase A output, 2026-05-08)

> Walked every public item out of `crates/host/src/lib.rs` end-to-end against the three real consumers — `crates/cli` (production), `crates/codegen` snapshots (Rust template surface), and `packages/node` (current host-only napi). Findings ranked by impact on the napi seam + ergonomic value to in-tree Rust users.

#### Top tier — blocks clean napi binding

**A1 — `DeployedContract<W>` and `FoundContract<W>` are byte-identical and should collapse**

Both structs carry the same four fields:
```rust
pub deploy_tx_data: FinalizedDeployTxData<RuntimeValue>
pub call_tx: CircuitCallTx<W>
pub circuit_maintenance_tx: CircuitMaintenanceTxInterfaces
pub contract_maintenance_tx: ContractMaintenanceTx
```
`DeployedContract::into_found()` is a no-op shim that exists *because* the shapes are identical. Worse, `find_deployed_contract` synthesizes a half-fake `FinalizedDeployTxData`:
```rust
private: UnsubmittedDeployTxPrivateDataFull::<RuntimeValue> {
    signing_key,                            // resolved
    initial_private_state: RuntimeValue::Null,                  // FAKE
    initial_zswap_local_state: CompactZswapLocalState::empty(...), // FAKE
    unproven_tx: None,                                           // FAKE
    new_coins: Vec::new(),                                       // FAKE
},
```
The type promises data the find-path can't produce. Both `crates/cli/src/commands/contract/call.rs` (the one in-tree consumer of `find_deployed_contract`) and `verify.rs` immediately discard everything except `call_tx`/`contract_address`.

**Fix**: one type. Both paths actually produce a real `FinalizedTxData` (find calls `watch_for_deploy_tx_data`), so it's non-optional:
```rust
pub struct DeployedContract<W: Witnesses + 'static> {
    pub contract_address: ContractAddress,
    pub initial_contract_state: ContractState<InMemoryDB>,
    pub signing_key: SigningKey,
    pub finalized_deploy_tx: FinalizedTxData,
    pub call_tx: CircuitCallTx<W>,
    pub circuit_maintenance_tx: CircuitMaintenanceTxInterfaces,
    pub contract_maintenance_tx: ContractMaintenanceTx,
}
```
Drop `FoundContract`. Drop the synthesized `FinalizedDeployTxData` on the find path.

---

**A2 — Three-tier options proliferation (deploy)**

```
DeployContractOptions    → SubmitDeployTxOptions    → UnprovenDeployTxOptions
{constructor_args,         {unproven: Unproven...,    {constructor_args,
 initial_private_state,     persistent_state}          initial_private_state,
 signing_key: Option<>,                                signing_key: SigningKey,
 additional_*_mappings,                                additional_*_mappings,
 current_time,                                         current_time,
 network_id,                                           network_id,
 persistent_state,                                     fee_balancing}
 fee_balancing}
```
Same fields three times. `deploy_contract`'s entire body is sample-fresh-key-if-None plus a copy into `submit_opts`. `submit_deploy_tx`'s body is `create_unproven_deploy_tx → submit_tx → persist`. The middle layer does no real work.

Same shape on the call side:
```
CallOptions<PS>    → SubmitCallTxOptions    → UnprovenCallTxOptions
                     {unproven: Unproven...,
                      serialize_next_private_state,
                      pre_submit}
```

**Fix**: two layers, not three. Lift `signing_key: Option<SigningKey>` + sample-fresh logic into `UnprovenDeployTxOptions` itself (or into `create_unproven_deploy_tx`). Top-level `deploy_contract(rng, executable, providers, opts: DeployContractOptions)` becomes a thin alias for `create_unproven_deploy_tx → submit_tx → persist`. Use `bon::Builder` so the compile-time-required + sensibly-defaulted fields shape is enforced once. Same restructure on the call side: collapse `SubmitCallTxOptions` → `UnprovenCallTxOptions { …, serialize_next_private_state, pre_submit }`.

---

**A3 — Dead `<PS, R>` generics on `tx_model.rs`**

`UnsubmittedCallTxData<PS, R>`, `FinalizedCallTxData<PS, R>`, `SubmittedCallTx<PS, R>`, `FinalizedDeployTxData<PS>`, `UnsubmittedDeployTxData<PS>` etc. all carry `<PS, R>` generics. **Every caller in the workspace pins both to `RuntimeValue`**. The generic was speculative for typed PS/R support that never landed (and the runtime layer settled on `RuntimeValue` as the single canonical type).

**Fix**: drop the generics, hardcode `RuntimeValue` everywhere. Removes ~40 `where PS: Clone + Send + Sync + 'static` clauses across the crate. `TransactionContextImpl<PS, R>` similarly collapses to non-generic (one less type parameter on the napi seam).

---

**A4 — `tx_model.rs` partial-fields hierarchy is over-decomposed**

Five deploy-tx data shapes:
- `UnsubmittedDeployTxPublicData`
- `UnsubmittedDeployTxPrivateData<PS>`
- `UnsubmittedDeployTxPrivateDataFull<PS>`
- `UnsubmittedDeployTxDataBase<PS>`
- `UnsubmittedDeployTxData<PS>`
- `FinalizedDeployTxDataBase<PS>` / `FinalizedDeployTxPublicData` / `FinalizedDeployTxData<PS>`

Eight types for "deploy tx, varying levels of finalized". The CLI + node bindings only consume `UnsubmittedDeployTxData` and `FinalizedDeployTxData`. Rest are unused decomposition copied from the TS discriminated-union shape.

**Fix**: keep `UnsubmittedDeployTxData`, `FinalizedDeployTxData`, `UnsubmittedCallTxData`, `FinalizedCallTxData`, `UnsubmittedTxData`. Delete the rest. Combined with **A3**, the type count drops from ~15 to ~5.

---

#### Mid tier — improves Rust ergonomics + flows downstream into napi

**B1 — `CircuitCallTx::call` is one-shot; CLI bypasses it for staged calls**

The `--emit-*` / `--no-submit` flag matrix in `crates/cli/src/commands/contract/call.rs:256-340` reimplements the full unproven → prove → balance → submit pipeline by reaching into providers directly, because `CircuitCallTx::call(...)` is all-or-nothing. The `pre_submit` hook intercepts at one point only. This is the only consumer of staged calling but it's the most important one — the moment a JS user wants `--emit-unproven-tx`-style intermediate access (debugging, manual signing, batch coordination) the same workaround lands across the FFI seam.

**Fix**: expose the pipeline as separable methods on `CircuitCallTx<W>`:
```rust
impl<W: Witnesses + 'static> CircuitCallTx<W> {
    pub async fn build_unproven(...) -> UnsubmittedCallTxData;
    pub async fn prove(...) -> ProvenTx;
    pub async fn balance(...) -> FinalizedTx;
    pub async fn submit(...) -> FinalizedTxData;
    pub async fn call(...) -> FinalizedCallTxData;  // existing one-shot
}
```
The CLI staged path collapses to ~30 lines. The napi binding gets the same shape for free.

---

**B2 — `MaintenanceDefaults` resolution is asymmetric**

`CircuitMaintenanceTx::insert_verifier_key(rng, vk, options: Option<MaintenanceOptions>)` resolves `Option<>` against `providers.maintenance_defaults` via a private `resolve_maintenance_options` fn in `tx_interfaces.rs`. But the underlying `submit_insert_verifier_key_tx(rng, providers, RustInsertOpts {…})` doesn't know about `MaintenanceDefaults` — direct callers (the `packages/node` napi wrapper, and any custom consumer) get no fallback.

**Fix**: hoist the resolution into the bare submit fns *or* remove `MaintenanceDefaults` entirely (callers always know chain-tip + network at call time). I lean toward **remove** — the `Arc<dyn Fn() -> Timestamp + Send + Sync>` shape doesn't translate cleanly across the napi boundary anyway (Q1/Q2 of Phase C revisits this), and "two ways to specify per-call overrides" is exactly the kind of fork that proliferates.

---

**B3 — `ledger_readers::read_*_atoms` is a misshapen wrapper**

The seven `read_<shape>_atoms(providers, address, index)` async fns return raw `AtomBuffer` / `Vec<(AtomBuffer, AtomBuffer)>` / `MerkleTreeSnapshot` — the consumer (CLI `read.rs`, codegen `walker::walk_*`) then has to project against a `TypeDescriptor` to get a value. Two-step process. The runtime side already presents a one-shot decode in `ContractStateHandle.read*Field(state)` (sync) on the JS side, and codegen-emitted `CounterLedger::round() -> Result<u64>` on the Rust side.

The CLI's `read.rs` does the two-step manually because it doesn't have descriptor knowledge at compile time. Fine — but the host wrapper just bundles "fetch state + slice field". Generated typed code (Rust + TS) walks the bytes itself with the descriptor it already knows.

**Fix options**:
- (a) Replace with one async helper `query_contract_state_full(providers, address) -> ContractState<InMemoryDB>` and drop the per-shape async slicers. Caller projects with `walker::*` synchronously. Preferred — minimal API.
- (b) Keep them as a convenience but document them as "raw atom buffers, decode separately". Status quo, just clearer.

I recommend (a). The CLI's `read.rs` shrinks proportionately. Generated TS already lives on `ContractStateHandle` (state-fetched-once-decode-many).

---

#### Low tier — polish

**C1 — `CircuitMaintenanceTxInterfaces` uses `Vec<(CircuitId, ...)>` for keyed lookup.** O(n). Switch to `IndexMap` (preserves insertion order, O(1) lookup). Trivial.

**C2 — `executable` parameters take `Arc<IrExecutable<W>>` strictly.** Codegen-emitted `Counter::executable() -> &Arc<IrExecutable<W>>` returns `&Arc`, so callers do `counter.executable().clone()`. Prefer `executable: impl Into<Arc<IrExecutable<W>>>` so both `Arc<…>` and `&Arc<…>` work. Trivial.

**C3 — Stale `serde_json::Value` references in option struct docs.** `UnprovenDeployTxOptions::initial_private_state` actually holds `RuntimeValue` (since the runtime split). Docstrings still talk about `serde_json::Value`. Fold into the **A3** sweep when collapsing generics.

**C4 — `_unused_finalized_tx_data_anchor()` in `transaction.rs:447`.** Vestigial dead-code anchor — should be deleted (memory feedback says no `_unused()` stubs).

#### Out of scope — defer

- **D1 — Scoped-tx ergonomics**: `with_contract_scoped_transaction` + `submit_call_tx(…, tx_ctx: Option<&Arc<TransactionContextImpl<…>>>)` is fine for now. Single test consumer; napi consumers don't need it Phase C. Revisit when a JS consumer asks.
- **D2 — `MaintenanceDefaults` napi mapping**: depends on B2 outcome. If we remove `MaintenanceDefaults`, this evaporates.

#### Mapping audit findings → Phase B commits

Suggested ordering — each commit ships logically + workspace tests stay green at the tip:

1. `refactor(host): collapse FoundContract into DeployedContract` (A1, A4 partial)
2. `refactor(host): drop dead <PS, R> generics in tx_model + transaction` (A3)
3. `refactor(host): consolidate options structs (deploy + call), 3-tier → 2-tier` (A2)
4. `refactor(host): trim tx_model.rs partial-field shapes` (A4)
5. `feat(host): staged CircuitCallTx — build_unproven/prove/balance/submit methods` (B1)
6. `refactor(host): replace read_*_atoms with single query_contract_state_full + walker docs` (B3)
7. `refactor(host): hoist or remove MaintenanceDefaults` (B2)
8. `refactor(host): IndexMap-backed CircuitMaintenanceTxInterfaces + executable: impl Into<Arc<…>>` (C1, C2)
9. `chore(host): cleanup — drop _unused_anchor, fix stale serde_json::Value docs` (C3, C4)

Workspace tests stay ≥ 1081 at every tip. Most commits are pure-refactor + test-rename; no behaviour change.

#### Mapping audit findings → Phase C napi shape

A1 + A2 + A3 + A4 land **before** the napi bindings → the bindings collapse to mechanical wrappers:
- `DeployedContract` napi class ↔ `moonproof_host::DeployedContract` (one type, not two).
- `deployContract(executable, providers, options)` napi free fn → one option struct, no nested `unproven: …` indirection.
- `circuitCallTx.buildUnproven() / prove() / balance() / submit() / call()` → mirrors B1's staged Rust API, eliminates the JS-side staged workaround.

Once Phase B lands, Phase C is `#[napi]` annotations + `Buffer`/`Uint8Array` marshaling + the `RuntimeValue` ↔ JS marshaling helpers (extract into shared crate per Phase C plan).

#### Q1 / Q2 / Q3 architectural questions — initial leans (subject to user OK)

- **Q1 (witnesses bridge)**: lean **(a) JS callback** — codegen-emitted TS already builds the dispatcher in the `Contract` constructor + exposes it as `witnessesCallback`. Bridging by class identity (b) gains nothing while costing an extra `WitnessesIn` extractor. Confirmed by the `packages/node/src/callbacks.rs::ProvenTxIn` pattern's complexity — same machinery for one more type isn't worth it for the witness path.
- **Q2 (IR / contract identity acceptance)**: lean **(b) structurally-typed `{ runtimeIrCborBytes, witnessesCallback }`**. Generated TS exposes both fields; JS users pass `await deployContract(contract, providers, options)` and TS structural typing matches. Update Phase D codegen to surface `runtimeIrCborBytes: Uint8Array` (decoded once from `RUNTIME_IR_CBOR_BASE64`) + `witnessesCallback: WitnessCallback` as readonly fields on `Contract<PS, W>`.
- **Q3 (DeployedContract owns IrExecutable)**: **yes** — needed for `.call(...)` invocations. JS-side users see only the contract handle.

---

### Files to read first (next session)

```
crates/host/src/lib.rs                      # pub re-exports — the shopping list
crates/host/src/deploy_contract.rs          # deploy orchestrator
crates/host/src/find_deployed_contract.rs   # find orchestrator
crates/host/src/submit_call_tx.rs           # call submission
crates/host/src/submit_*_vk_tx.rs           # 3 maintenance flows
crates/host/src/tx_interfaces.rs            # CircuitCallTx<W> + CallOptions
crates/host/src/tx_model.rs                 # FinalizedDeployTxData / FinalizedCallTxData / etc.
crates/host/src/tx_phase.rs                 # UnprovenTx / ProvenTx / FinalizedTx
crates/host/src/providers/mod.rs            # ContractProviders + builder
crates/host/src/ledger_readers.rs           # async ledger reads (currently raw AtomBuffer)
crates/host/src/sync.rs                     # Watcher + spawn_sync
crates/host/src/state_fold.rs               # fold_contract_actions
crates/host/src/transaction.rs              # with_contract_scoped_transaction

crates/codegen/tests/snapshots/counter_rs.snap   # what generated Rust looks like today
crates/codegen/src/rust/                          # Rust emitter source

crates/runtime/src/lib.rs                   # for the IrExecutable<W> + Witnesses surface
crates/runtime/src/ir_executable.rs         # the executor that host fns drive

crates/cli/src/commands/contract/deploy.rs  # an in-tree consumer driving moonproof-host
crates/cli/src/commands/contract/call.rs
crates/cli/src/commands/contract/read.rs

templates/rust/counter/                     # what the user's scaffolded project looks like

packages/runtime/src/napi/                  # patterns for napi-rs class wrappers + RuntimeValue marshaling (copy/learn for the node bindings)
packages/runtime/index.d.ts                 # the TS surface generated code consumes
packages/runtime/dts-header.d.ts            # the RuntimeValue type alias header pattern

packages/node/src/lib.rs                    # current host-only surface
packages/node/src/callbacks.rs              # provider adapters + tx-phase handles + the *In extractor pattern (lines 178+)
packages/node/src/providers.rs              # ContractProviders builder
packages/node/src/maintenance.rs            # existing mechanical wrappers (good template for new ones)
packages/node/src/types.rs                  # napi-side type wrappers

docs/RULES.md                               # workspace-level rules
docs/BINARY_SIZE.md                         # release profile + wasm-opt config
docs/rfcs/0005-providers-ergonomics-refactor.md   # context for current providers shape
docs/rfcs/0006-cross-ecosystem-ffi-ergonomics.md  # context for FFI seam (typed tx phases, builder)
```

### Hard constraints (carry forward from this session)

- **Audit before deciding**: enumerate alternatives + trade-offs in writing before modifying code. The host crate's API has 50+ public items — a refactor that "feels right" but isn't grounded in the actual call-graph of users (CLI, generated Rust contracts, planned napi binding) will produce churn.
- **No half-finished APIs**: don't ship a `DeployedContract` napi class without a working `.call(...)` method. Don't ship `deployContract` without a paired `findDeployedContract`. Each lifecycle entry point is incomplete on its own.
- **Discuss architecture trade-offs the moment a question surfaces**: if Q1/Q2/Q3 above feel ambiguous, propose 2–3 alternatives with trade-offs and ask. Don't pre-commit to a path that breaks the codegen contract.
- **Logical commits, only the tip needs to build**: split into chunks like `refactor(host): collapse DeployedContract + FoundContract` → `refactor(host): consolidate options structs` → `feat(packages/node): lifecycle wrappers (deploy/find/call)` → `feat(codegen/ts): expose runtimeIrCborBytes + witnessesCallback on Contract`.
- **No silent scope cuts**: if the audit reveals the refactor is bigger than expected, say so and ask before trimming.
- **Use bun, not npm**.
- **Codegen depends on runtime ONLY** — never `@moonproof/node-contracts` or `@moonproof/sdk`.
- **Generated code matches upstream compactc shape** — `Contract<PS, W>` + `circuits` + `initialState` + free `ledger()` only; lifecycle wrappers (`deploy` / `find` / `call` / `submit`) must NOT be emitted into the contract module.
- **`moonproof_host` is the canonical Rust orchestrator** — `@moonproof/node-contracts` is a thin wrapper. Don't add JS-only logic that should live in the host crate.

### Use-this-prompt-verbatim to start the next session

```
Continue moonproof — Phases C → D → E → F → G. The host crate
audit + refactor (Phases A + B from the prior plan) is DONE in nine
commits ending at 5ea667d; do NOT redo it. Read the "Host crate
audit + refactor — outcomes" section of docs/HANDOVER.md FIRST for
the current public API shape (Contract<W> enum, ContractCalls
staged methods, DeployOptions / BuildCallOptions, query_full /
query_public / query_with_private_state in chain_state, etc.).
Then read "Pending — napi bindings + codegen + rename" for the
sequencing of Phases C–G.

Workflow:

1. Phase C — napi bindings in packages/node. Wrap the cleaned host
   API: deploy_contract, find_deployed_contract, Contract<W>
   accessors, ContractCalls staged methods (build_unproven / prove
   / balance / submit / submit_and_wait), CallOptions, DeployOptions,
   BuildCallOptions, query_full / query_public / query_with_private_state.
   Reuse the *In extractor pattern from packages/runtime/src/napi/
   for cross-class identity. Decide Q1 / Q2 / Q3 architectural
   questions (see HANDOVER for the leans) before writing — propose
   options if you disagree with the leans, get OK.

2. Phase D — update crates/codegen/src/ts.rs so emitted Contract
   exposes `runtimeIrCborBytes: Uint8Array` (decoded once from
   RUNTIME_IR_CBOR_BASE64) + `witnessesCallback: WitnessCallback`
   as readonly fields. Refresh snapshots:
   `INSTA_UPDATE=always cargo test -p moonproof-codegen --test golden`.

3. Phase E — verify the codegen-emitted Rust still compiles against
   the refactored host crate. The emitted code depends on
   moonproof_runtime ONLY (memory rule), so it likely needs zero
   changes — confirm by running:
   `cargo test -p moonproof-codegen --test emitted_compiles -- --ignored`
   (4/4 fixtures must pass).

4. Phase F — end-to-end verify:
   - cargo test --workspace --lib (must stay ≥ 1078; flaky
     witness-adapters script test under parallel exec is unrelated,
     retry once)
   - cargo test -p moonproof-codegen --test emitted_compiles -- --ignored
   - cargo test -p moonproof-codegen --test ts_emit_compiles -- --ignored
   - cd packages/runtime && bun test
   - cd packages/node && bun run build
   - new packages/node/__test__/lifecycle.test.ts driving a generated
     counter through deploy → call → read against `moonproof dev`
     harness (gated `if (!process.env.MOONPROOF_LIVE) return;`)

5. Phase G — crate + package rename (do this LAST, after C–F land):
   - Rust: crates/host/ → crates/contracts/, package
     `moonproof-host` → `moonproof-contracts`, module path
     `moonproof_host::*` → `moonproof_contracts::*`. ~63 files.
   - JS: packages/node/ → packages/node-contracts/, workspace
     `@moonproof/node-contracts` → `@moonproof/node-contracts`. The napi
     cdylib crate name `moonproof-node-bindings` is internal —
     leave or rename to match.
   - Update workspace package.json `workspaces` array, root README,
     CLAUDE.md, every package README that mentions `@moonproof/node-contracts`.
   - One commit. Mechanical width doesn't compose with logical
     refactor commits, so isolate.

Hard rules (in HANDOVER + memory):
- Present API redesign options before editing (names, signatures,
  generics, return shapes); get explicit OK
- No half-finished APIs (every lifecycle entry point complete)
- Discuss architecture trade-offs the moment a question surfaces
- Logical commits, only tip needs to build
- No silent scope cuts
- No phase / planning / RFC / "this commit" meta in commit messages
- bun, not npm
- Codegen depends on runtime ONLY (never moonproof_host /
  moonproof_contracts)
- Generated code matches upstream compactc shape (no lifecycle
  wrappers in emitted Contract module)
- Workspace tests ≥ 1078 (3 deleted MaintenanceDefaults-resolver
  tests; flaky witness-adapters script test is pre-existing)

What's done — don't redo:
- @moonproof/runtime full surface (napi + wasm) — 1:1 mirror of
  moonproof_runtime's pub items
- TS codegen rewritten to depend only on @moonproof/runtime; emits
  upstream-shape Contract<PS, W> + circuits + initialState + free
  ledger() + pureCircuits
- Generated TS validated against the real index.d.ts via tsc
  --noEmit (4/4 fixtures)
- Generated Rust + Rust emit-and-compile gate (4/4 fixtures)
- packages/native-* renamed to packages/node-* (chore commit
  5302a10)
- packages/node currently has providers + tx-phase + maintenance
  napi wrappers; LIFECYCLE entry points are still missing (Phase C
  lands them)
- Workspace [profile.release] size-optimized; napi 11M → 2.8M,
  wasm 6.4M → 1.7M / 532K gzip; docs/BINARY_SIZE.md
- moonproof-host crate audit + refactor (nine commits 39b5d9a..5ea667d):
  Contract<W> enum, ContractCalls staged methods, DeployOptions /
  BuildCallOptions, generic drop, deploy-tx shape trim,
  MaintenanceDefaults removal, query_full + chain_state,
  IndexMap-backed maintenance interfaces, dead anchor + stale doc
  cleanup. See HANDOVER's "Host crate audit + refactor — outcomes"
  for the full public-API shape.

Phase C / D / E / F / G start fresh. Don't reopen any of the host
refactor decisions unless the napi binding shape forces a real
constraint that the audit didn't surface.
```

## Pending — UniFFI runtime/sdk split + multi-language codegen

Mirror the napi runtime/contracts split on the UniFFI side so the same architectural rule applies across every host language: **codegen-emitted host code depends on the runtime crate ONLY** — never the lifecycle SDK. Adds **Python / Kotlin / Swift / C# / Go / Ruby** to the codegen target list (Rust + TS already shipped). Every UniFFI-supported language is first-class — none are "deferred" or "phase 2".

### Goal

`crates/ffi` (12,177 LoC, single cdylib) bundles four concerns:

| Concern | Files | LoC | Mirrors Rust crate |
|---|---|---|---|
| Runtime (IR exec, value marshaling, ledger reads) | `runtime.rs`, `runtime_value.rs`, `runtime_state.rs`, `runtime_ir_introspection.rs` | ~1,000 | `moonproof-runtime` |
| Lifecycle / providers / maintenance | `runtime_providers.rs`, `runtime_entry_points.rs`, `runtime_builtin_providers.rs`, `runtime_maintenance.rs` | ~3,000 | `moonproof-contracts` |
| Wallet | `wallet/*` (24 files) | ~4,000 | `moonproof-wallet` |
| Prover / Keystore / Node / Indexer | `prover.rs`, `keystore.rs`, `node.rs`, `indexer*.rs` | ~2,000 | corresponding crates |

Split into two crates:

1. **`crates/ffi` (NEW)** — wraps `moonproof-runtime` 1:1 via UniFFI. Codegen-emitted Python / Kotlin / Swift / C# host code depends on this only.
2. **`crates/ffi` (renamed from `crates/ffi-uniffi`)** — wraps `moonproof-contracts` + `moonproof-wallet` + `moonproof-prover` + `moonproof-keystore` + node-client + indexer-client. Lifecycle SDK for non-JS hosts.

### Why two cdylibs (not three+, not one)

UniFFI types have **class identity per cdylib** — a `RuntimeValue` defined in `runtime-ffi`'s cdylib is a different Python/Kotlin class from one in `sdk-ffi`'s cdylib. Cross-cdylib value passing requires bytes-round-trip at the boundary OR UniFFI's external-types feature (still bytes-marshaling at runtime + extra build complexity).

The napi side dodges this because `RuntimeValue` rides as native JS values (`null` / `boolean` / `bigint` / `Uint8Array` / `string` / `Array` / object), no class identity. UniFFI has no equivalent — every Rust type maps to a host-language class.

The 2-crate split works in UniFFI **only with the bytes-and-callback pattern** (same as napi's `CompiledContract`):

```python
# Codegen-emitted Python imports runtime-ffi only:
from moonproof import IrExecutable, RuntimeValue, ...

class Contract(...):
    runtime_ir_cbor_bytes: bytes
    witnesses_callback: WitnessesCallback  # callback interface from runtime-ffi
    ...

# User code separately imports sdk-ffi:
from moonproof import compile_contract, deploy_contract

compiled = compile_contract(contract.runtime_ir_cbor_bytes, contract.witnesses_callback)
deployed = await deploy_contract(compiled, providers, options)
```

`sdk-ffi.compile_contract(bytes, callback)` constructs its OWN `IrExecutable` internally. No cross-cdylib type sharing.

**Rejected: 3+ crates** (split wallet / prover separately) — every additional cdylib multiplies per-platform release artefacts (5 platforms × N cdylibs = exponential build/release work) and forces more bytes-round-trips. Marginal codegen-size benefit isn't worth it.

**Rejected: single cdylib** (no split) — codegen output for Python / etc. would import the whole SDK, violating the "codegen depends on runtime ONLY" rule and bloating user projects. Same reason TS codegen depends on `@moonproof/runtime` not `@moonproof/node-contracts`.

### Sequencing for next session(s)

#### Phase A — extract `runtime-ffi`

```
crates/ffi/
  Cargo.toml                       # cdylib + staticlib + rlib
  src/
    lib.rs                         # uniffi::setup_scaffolding!() + crate-root version fn
    runtime_value.rs               # moved from ffi-uniffi
    runtime_state.rs               # moved
    runtime_ir_introspection.rs    # moved
    runtime.rs                     # moved (IrExecutable, witnesses callback iface)
  tests/round_trip.rs
```

Cargo.toml: `crate-type = ["cdylib", "staticlib", "rlib"]`. Depends on `moonproof-runtime`, `moonproof-runtime-ir`, `uniffi`.

Surface mirrors `packages/runtime` 1:1: `IrExecutable` / `RuntimeIrHandle` / `Witnesses` callback interface / `RuntimeValue` enum / `ContractStateHandle` / walker free fns / `CompactZswapLocalState` / etc.

#### Phase B — rename `sdk-ffi` → `sdk-ffi`, drop runtime modules

Drop the `runtime_*.rs` modules (now in runtime-ffi). Add new modules mirroring napi's `packages/node-contracts`:

- `contract.rs` — `CompiledContract` (bytes-and-callback ctor) + `DeployedContract` + `ContractCalls` staged pipeline + lifecycle entry points (`compile_contract`, `deploy_contract`, `find_deployed_contract`).
- `chain_state.rs` — `query_full` / `query_public` / `query_with_private_state` free fns.

Keep unchanged: `error.rs`, `keystore.rs`, `prover.rs`, `node.rs`, `indexer*.rs`, `wallet/*`.

Rename storm: ~70 files (consumer `use` lines + Cargo.toml deps + `crates/ffi` → `crates/ffi` workspace member entry + dist artefact names).

#### Phase C — codegen emitters per language

For each of Python / Kotlin / Swift / C# / Go / Ruby, write `crates/codegen/src/{python,kotlin,swift,csharp,go,ruby}.rs` emitting one `<name>.{py,kt,swift,cs,go,rb}` source file per contract. Surface mirrors the TS emit:

- `Contract` class (or equivalent — Go uses a struct + methods; otherwise a class) with `runtime_ir_cbor_bytes` + `witnesses_callback` + `circuits.*` + `initial_state(ctx)` fields/methods
- Free `ledger(state)` fn
- `pure_circuits` const equivalent
- Imports from `runtime-ffi`'s host bindings only — never `sdk-ffi`

Tests:

- Golden snapshot per (language, fixture) → `crates/codegen/tests/snapshots/{counter,mint,vault,registry}_{py,kt,swift,cs,go,rb}.snap` (24 new snapshots).
- Emit-and-compile gate per language tooling:
  - Python: `python -m py_compile <file.py>` (or `ruff check`)
  - Kotlin: `kotlinc -include-runtime -d /tmp <file.kt>`
  - Swift: `swiftc -typecheck <file.swift>`
  - C#: `dotnet build` against a minimal `.csproj`
  - Go: `go vet` + `go build` against a minimal `go.mod`
  - Ruby: `ruby -c <file.rb>` (syntax-check; runtime exec gated on the bindgen install)

  Each gate `--ignored` so CI can opt in once toolchains are pinned.

Each language emitter ≈ 300–600 LoC + ~300 LoC of golden snapshots. Go uses [uniffi-bindgen-go](https://github.com/NordSecurity/uniffi-bindgen-go) (third-party but stable + mirrors the upstream metadata reader); Ruby uses [uniffi-bindgen-ruby](https://github.com/cargo-zigbuild/uniffi-bindgen-ruby) or the official UniFFI Ruby backend. Toolchain pins go in `Cargo.toml` `[workspace.metadata.uniffi-bindgens]`.

#### Phase D — verify end-to-end

- `cargo test --workspace --lib` (must stay ≥ 1078)
- `cargo test -p moonproof-codegen --test emit_compiles_{py,kt,swift,cs,go,rb} -- --ignored` (4 fixtures × 6 languages = 24/24)
- UniFFI bindgen sanity per language: `uniffi-bindgen generate --library target/debug/libmoonproof_ffi.so --language python -o /tmp/py-runtime` → `python -c "import moonproof"` succeeds. Same for Kotlin / Swift / C# / Go / Ruby.

#### Phase E — example dapps per language

`examples/{python,kotlin,swift,csharp,go,ruby}-counter/` driving deploy → call → read against `moonproof dev`. Each gated on a live env var (mirrors `MOONPROOF_LIVE` from `packages/node-contracts/__test__/lifecycle.test.ts`).

### Open architectural questions

- **Witnesses callback shape across UniFFI** — `interface Witnesses { fn invoke(args: WitnessInvokeArgs) -> WitnessInvocation }`. UniFFI callback interfaces are first-class typed objects (unlike napi's raw `Function<'_>`). Codegen-emitted host code provides an implementation. No `Send`/async issues that forced the napi two-step ctor.
- **Async lifecycle entry points** — UniFFI 0.28+ supports async. `compile_contract(...)` stays sync (ctor); `deploy_contract(...)` etc. are async. Closer to "single-step" than napi's `CompiledContract` + `await deployContract(...)` split.
- **Cross-cdylib callback types** — `WitnessesCallback` is defined in `runtime-ffi` but consumed by `sdk-ffi`'s `compile_contract`. UniFFI's external-types feature lets sdk-ffi import the type's metadata; runtime-side glue still happens via the cdylib that defines it. Confirm this works with a 3-line UniFFI prototype before committing the architecture.
- **CLI codegen wiring** — `moonproof codegen --lang python|kotlin|swift|csharp` is currently a stub (`Possible values` lists them but no emitter). Wire each new emitter in-process (no subprocess), like Rust + TS.

### Hard constraints (carry forward)

- Codegen-emitted host code depends on `runtime-ffi` ONLY — never `sdk-ffi`. Same rule that gates `@moonproof/runtime` vs. `@moonproof/node-contracts` on the napi side.
- Generated host code matches the napi pattern: `Contract<PS, W>` analog with `runtime_ir_cbor_bytes` + `witnesses_callback` + `circuits.*` + `initial_state(ctx)` + free `ledger(state)`. **No lifecycle wrappers in emitted code.**
- Use bytes-and-callback for cross-cdylib lifecycle wiring; never expose `runtime-ffi` class instances as parameters to `sdk-ffi` functions.
- Workspace tests stay ≥ 1078 at every commit boundary.

### Notes

- WASM is **not** a UniFFI target. The browser path is already covered end-to-end by `@moonproof/runtime`'s `wasm-bindgen` build (see `packages/runtime/src/wasm/`); host languages that target the browser route through that, not through UniFFI.

## Open follow-ups (deferred — out of "host audit + node bindings" scope)

- **TS template scaffold** — `templates/typescript/counter/` for `moonproof init --language typescript`. Mirrors `templates/rust/counter`; package.json with `@moonproof/runtime` dep + `@moonproof/sdk` / `@moonproof/node-contracts` dev-deps.
- **Cross-binary `Witnesses` class identity** — if napi Q1 ever flips to "(b) accept @moonproof/runtime's `Witnesses` class via napi", implement the `WitnessesIn` extractor (pattern in `packages/node-contracts/src/callbacks.rs::ProvenTxIn`). Today's Q1=(a) bytes-and-callback path makes this unnecessary.
- **`@moonproof/sdk` integration** — single ergonomic API that bridges generated `Contract<W>` (from `@moonproof/runtime`) to lifecycle helpers (from `@moonproof/node-contracts`). Lands AFTER the node bindings.
- **Sync watcher + state fold** in `@moonproof/node-contracts` — `Watcher` class wrapping `moonproof_contracts::sync::Watcher`, `fold_contract_actions` napi free fn. Useful for indexer-driven dapps; ship after deploy/call/find core.

## Cross-references

- [RULES.md](RULES.md) — non-negotiable rules.
- [VISION.md](VISION.md) — what's being built.
- [BINARY_SIZE.md](BINARY_SIZE.md) — runtime binary size optimization layers + reproduction.
- [`packages/runtime/README.md`](../packages/runtime/README.md) — `@moonproof/runtime` surface + dual-backend resolution.
