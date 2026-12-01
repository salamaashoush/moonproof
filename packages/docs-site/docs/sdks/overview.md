# Multi-Language SDK Overview

Moonproof generates strongly typed contract bindings for **9 target languages** from a single compiled Compact contract (`runtime-ir.cbor` or lifted `contract/index.js`), backed by the same Rust execution, proving, and simulator engine.

## Supported targets

| Language | Codegen target | Published Runtime Package | Backing Transport |
| --- | --- | --- | --- |
| **Rust** | `lang = "rust"` | `moonproof` (single-crate SDK) | Direct Rust crate |
| **TypeScript / JS** | `lang = "typescript"` | `@moonproof/sdk`, `@moonproof/node`, `@moonproof/runtime` | NAPI native addon (Bun/Node) + Browser WASM (<800 KB gzip) |
| **Python** | `lang = "python"` | `moonproof` (PyPI platform wheels) | UniFFI native cdylib |
| **Go** | `lang = "go"` | `github.com/salamaashoush/moonproof-go` | UniFFI + cgo |
| **Kotlin / JVM** | `lang = "kotlin"` | `io.github.salamaashoush:moonproof` (Maven Central multi-platform JAR) | UniFFI + JNA |
| **Swift** | `lang = "swift"` | `github.com/salamaashoush/moonproof-swift` (SwiftPM + XCFramework) | UniFFI native framework |
| **C# / .NET** | `lang = "csharp"` | `Moonproof` (NuGet RID-packed) | UniFFI P/Invoke |
| **Ruby** | `lang = "ruby"` | `moonproof` (RubyGems platform gems) | UniFFI FFI |
| **Dart / Flutter** | `lang = "dart"` | Flutter / Dart FFI bridge (`crates/flutter-sdk`) | Native FFI |

## Multi-target codegen in `moonproof.toml`

Generate bindings for backend services, web apps, and mobile wallets simultaneously in one `moonproof build` pass:

```toml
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

Or invoke codegen ad-hoc:

```bash
moonproof codegen --lang python --out managed/counter/contract
moonproof codegen --watch
```

## Cross-language identifier safety

Moonproof's `crates/codegen-core` validates every Compact circuit name, ledger field, witness name, struct field, and enum variant against reserved keywords and case-normalization clashes across all 9 languages (`validate_binding_names`), surfacing clear diagnostics at build time rather than emitting broken generated code.

## Shared testing idioms across every language

Every language runtime exposes the same chain abstraction:
- **`chain_from_env()` / `ChainFromEnv`**: defaults to the fast in-process simulator and switches automatically to `localdev`, `preview`, or `preprod` when `moonproof test --chain <network> --wallet <name>` is passed — zero test edits required.
- **`as("bob")` / `asAccount("bob")`**: impersonate any named account declared in `[accounts.*]` (or deterministically derived from the name).
- **`with_snapshot` / `snapshot_scope`**: run state mutations inside a revertible snapshot block.
- **Automatic coverage & privacy audit hooks**: every language emits the exact same deep IR coverage and dynamic privacy audit fragments when run under `moonproof test --coverage --privacy-audit=fail`.
