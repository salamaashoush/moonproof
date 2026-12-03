---
title: Multi-Language SDK Overview
description: Strongly typed Midnight contract bindings, circuit simulator testing, live ZKIR v3.2 checks, and invariant fuzzing across 9 languages from a single Rust core.
---

# Multi-Language SDK Overview

Moonproof generates strongly typed contract bindings for **9 target languages** from a single compiled Midnight contract (`contract.mpir` / `MoonIr`), backed by one shared Rust execution, proving, auditing, and simulator engine.

## 9-Language Capability & Simulator Matrix

Every language exposes the same six declarative testing pillars (live ZKIR v3.2 verification, layered dynamic witnesses, structured per-contract state diffs, static `MP001`–`MP005` privacy auditing, 5D execution profiling, and stateful invariant fuzzing with delta-debugging shrinking) wrapped in each language's native idioms.

| Language | Bridge | Scoped Resource Idiom | Invariant Fuzzing DSL | Test Runner Integration |
| --- | --- | --- | --- | --- |
| [**Rust**](/sdks/rust) | Native crate | `chain.with_snapshot(\|c\| async { ... })` | `chain.invariants().action(...).invariant(...).run(cfg)` | `cargo test` (`#[moonproof_test::test]`) |
| [**TypeScript / JS**](/sdks/typescript) | NAPI-RS & WASM | `await using _ = await scopedWitness(...)` (`Symbol.asyncDispose`), `withSnapshot`, `withPrank` | `invariants(chain).action(...).invariant(...).run(cfg)` | `bun test` / `vitest` (`@moonproof/test` custom matchers) |
| [**Python**](/sdks/ffi-languages#python) | UniFFI | `with contract.witness(...)`, `with chain.snapshot_scope()`, `with chain.prank_scope(...)` | `@suite.action` & `@suite.invariant` decorators (sync + `AsyncChain`) | `pytest` / `unittest` (`assert_privacy_clean`, `assert_invariants_hold`) |
| [**Go**](/sdks/ffi-languages#go) | UniFFI + cgo | `defer chain.Destroy()`, `WithWitness`, `WithPrank`, `WithSnapshot` | Fluent `chain.Invariants().Action(...).Invariant(...).Run(cfg)` | `go test` (zero-dep `TestingTB` `Require*` helpers) |
| [**Kotlin**](/sdks/ffi-languages#kotlin) | UniFFI + JNA | `simulator().use { ... }`, `withWitness("k" to v)`, `withPrank`, `withSnapshot` | `@DslMarker` `chain.invariants { action(...) {}; invariant(...) {} }` | JUnit / `kotlin.test` + `kotlinx.coroutines` |
| [**Swift**](/sdks/ffi-languages#swift) | UniFFI XCFramework | `async` closures (`withWitness`, `withPrank`, `withSnapshot`) | `@resultBuilder` `chain.invariants { Action(...) {}; Invariant(...) {} }` | `swift test` / `XCTest` (`invariantAssert`) |
| [**C# / .NET**](/sdks/ffi-languages#c-and-net) | UniFFI P/Invoke | `await using (await handle.ScopedWitnessAsync(...))`, `BeginSnapshotAsync()`, `ScopedPrankAsync()` | Fluent `chain.Invariants().Action(...).Invariant(...).RunAsync(...)` | `dotnet test` / xUnit (`EnsurePassed()`) |
| [**Ruby**](/sdks/ffi-languages#ruby) | UniFFI FFI | `ensure`-backed blocks (`with_witness`, `with_prank`, `with_snapshot`) | `instance_eval` block & fluent `chain.invariants { action(...) {}; invariant(...) {} }` | Minitest / RSpec (`assert_privacy_clean!`) |
| [**Dart / Flutter**](/sdks/dart-flutter) | `flutter_rust_bridge` (FRB) | `finally`-backed async closures (`withWitness`, `withPrank`, `withSnapshot`) | Cascade `chain.invariants()..action(..)..invariant(..)` & fluent chaining | `dart test` / `flutter test` (`expect*` simulator helpers) |

## One Core, Zero Foreign Callbacks

Most cross-language testing toolkits either reimplement execution logic per language (causing behavioral drift) or pass foreign closures into Rust (causing FFI re-entrancy hazards, GIL deadlocks, and stack-overflow crashes across thread boundaries).

Moonproof avoids both traps with a two-layer architecture:

1. **Unified core (`moonproof-testkit`)**: All simulator state, Ledger execution, live ZKIR v3.2 verification (`set_zkir_check(true)`), layered `DynamicWitnesses`, structured `ContractStateDiff` computation, static `MP001`–`MP005` analysis, and 5D profiling live in one Rust crate.
2. **Pull-stepper invariant engine (`ChainInvariantSession`)**: Instead of invoking foreign language closures from inside Rust, the Rust fuzzer and delta-debugging shrinker expose a pull-based state machine (`next_step` -> `RunAction` | `CheckInvariant` | `Finished` -> `submit_action` / `submit_invariant`). Each host SDK drives this loop natively on its own runtime (Tokio, Bun/Node event loop, Python sync/`asyncio`, Go goroutines, Kotlin coroutines, Swift structured concurrency, .NET `Task`, Ruby VM, or Dart isolates) with zero cross-FFI callback re-entrancy.

For an architectural deep dive into all six simulator capabilities and how to design multi-contract invariant suites, see the [Circuit Simulator & Invariants Guide](/guides/simulator).

## Supported Packages & Transports

| Language | Codegen Target | Published Runtime Package | Backing Transport |
| --- | --- | --- | --- |
| **Rust** | `lang = "rust"` | `moonproof`, `moonproof-test`, `moonproof-testkit` | Direct Rust crates |
| **TypeScript / JS** | `lang = "ts"` or `"typescript"` | `@moonproof/node`, `@moonproof/test`, `@moonproof/wasm`, `@moonproof/runtime`, `@moonproof/sdk`, `@moonproof/midnight-js-provider`, `@moonproof/wallet`, `@moonproof/wallet-ui`, `@moonproof/react` | NAPI-RS native addon (Bun/Node) + Browser WASM (<800 KiB gzip) |
| **Python** | `lang = "python"` | `moonproof` (PyPI platform wheels) | UniFFI native cdylib |
| **Go** | `lang = "go"` | `github.com/salamaashoush/moonproof-go` | UniFFI + cgo |
| **Kotlin / JVM** | `lang = "kotlin"` | `io.github.salamaashoush:moonproof` (Maven Central multi-platform JAR) | UniFFI + JNA |
| **Swift** | `lang = "swift"` | `github.com/salamaashoush/moonproof-swift` (SwiftPM + XCFramework) | UniFFI native framework |
| **C# / .NET** | `lang = "csharp"` | `Moonproof` (NuGet RID-packed) | UniFFI P/Invoke |
| **Ruby** | `lang = "ruby"` | `moonproof` (RubyGems platform gems) | UniFFI FFI |
| **Dart / Flutter** | `lang = "dart"` | `moonproof_sdk` (`crates/flutter-sdk`) | `flutter_rust_bridge` v2 native FFI |

## Multi-Target Codegen in `moonproof.toml`

Generate typed bindings for backend services, web apps, and mobile wallets simultaneously from the compiled `contract.mpir` artifacts in a single `moonproof build` pass:

```toml title="moonproof.toml"
[[codegen.targets]]
lang = "rust"
out = "crates/backend/src/contracts"

[[codegen.targets]]
lang = "typescript"
out = "apps/web/src/contracts"

[[codegen.targets]]
lang = "swift"
out = "apps/ios/Sources/Contracts"

[[codegen.targets]]
lang = "dart"
out = "apps/flutter/lib/contracts"
```

Or invoke codegen ad-hoc for any target language, or verify structural IR drift in CI:

```bash title="Terminal"
moonproof codegen --lang ts --out apps/web/src/contracts
moonproof codegen --lang python --out managed/counter/contract
moonproof codegen --lang dart --out apps/flutter/lib/contracts
moonproof codegen --watch
moonproof codegen --check
```

:::info CLI Language Flag Naming
- **`moonproof codegen --lang`** accepts **`ts`** alongside `rust`, `python`, `go`, `kotlin`, `swift`, `csharp`, `ruby`, and `dart` (all **9** languages).
- **`moonproof.toml` `[[codegen.targets]]`** accepts either `lang = "ts"` or `lang = "typescript"`.
- **`moonproof init --language`** scaffolds **8** host languages using `typescript` (not `ts`); for Dart/Flutter projects, generate bindings into your Flutter workspace with `moonproof codegen --lang dart`.
:::

## Structural IR Drift Verification & Smart Helpers

- **IR lockfile verification (`moonproof codegen --check`):** Every codegen run writes a structural lockfile (`<name>.ir.lock.json`) capturing circuit, witness, and ledger shapes. Running `moonproof codegen --check` in CI compares your compiled `MoonIr` against `<name>.ir.lock.json` and fails if generated bindings are stale or out of sync.
- **Auto-generated `Either` recipient helpers:** Whenever a contract uses the standard `Either<ZswapCoinPublicKey, ContractAddress>` shape, emitters automatically attach ergonomic `.coinPublicKey(...)` and `.contract(...)` constructors alongside raw tagged fields so callers do not hand-build zero-padded opposite branches.
- **Cross-language identifier safety:** Moonproof's `codegen-core` validates every Compact circuit name, ledger field, witness name, struct field, and enum variant against reserved keywords and case-normalization collisions across all 9 target languages (`validate_binding_names`), surfacing actionable diagnostics at build time instead of emitting broken bindings.

## Shared Chain Abstraction

Every language runtime exposes the same chain switching and instrumentation model:

- `chain_from_env()` / `ChainFromEnv` defaults to the fast in-process simulator and switches automatically to `localdev`, `preview`, or `preprod` when `moonproof test --chain <network> --wallet <name>` is passed, with no test edits required.
- `as("bob")` / `as_account("bob")` binds a contract handle to any named account declared in `[accounts.*]` (or deterministically derived on the simulator).
- Automatic coverage and privacy audit hooks emit identical deep IR coverage and dynamic privacy audit fragments across all 9 languages under `moonproof test --coverage --privacy-audit=fail`.

## Language Guides

- [Rust SDK](/sdks/rust): codegen handles, `moonproof_testkit::Chain`, `moonproof_simulator::SimWorld`, async invariant builder
- [TypeScript, Node & Browser WASM](/sdks/typescript): `@moonproof/node`, `@moonproof/test`, `await using` scopes, `@moonproof/wasm`, `@moonproof/wallet`, `@moonproof/react`
- [Python, Go, Kotlin, Swift, C# & Ruby SDKs](/sdks/ffi-languages): all six UniFFI languages with ergonomic simulator APIs
- [Dart & Flutter SDK](/sdks/dart-flutter): `moonproof_sdk` via `flutter_rust_bridge`, pure-Dart simulator testing, and mobile wallet integration
