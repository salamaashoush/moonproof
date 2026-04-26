# Kotlin bindings for Moonproof

Generated artifacts for the Kotlin / JVM host language. Source of truth
lives in [`crates/ffi-uniffi`](../../crates/ffi-uniffi); this directory
only holds generated output and host-language-only scaffolding.

Produced from [RFC 0001 — Multi-language FFI
bridges](../../docs/rfcs/0001-multi-language-ffi-bridges.md). The same
proc-macro-declared FFI surface drives every other binding (Python,
Swift, Go, .NET, …); behavior is identical across hosts and verified
by a cross-binding contract suite.

## Layout

```
bindings/kotlin/
├── libmoonproof_ffi.so       (cdylib copied next to the module)
└── uniffi/
    └── moonproof/
        └── moonproof.kt      (generated bindings — `package uniffi.moonproof`)
```

Hosts depend on the generated module via `import uniffi.moonproof.*`.
Errors surface as `uniffi.moonproof.<TypeName>Exception` (UniFFI
renames Rust `*Error` to `*Exception` in Kotlin to stay clear of
`kotlin.Error` semantics).

## Surface

The full FFI surface is enumerated in
[`crates/ffi-uniffi/README.md`](../../crates/ffi-uniffi/README.md).
A few key Kotlin-specific notes:

- Async functions are `suspend` — call from `runBlocking { … }` or any
  other coroutine context.
- `RuntimeError` (the runtime crate's flattened error) renames to
  `RuntimeException` in Kotlin's namespace; reference it as
  `uniffi.moonproof.RuntimeException.Runtime` to avoid `kotlin.RuntimeException`.
- Callback interfaces (`SigningProvider`, `Witnesses`, the six provider
  callbacks) are plain Kotlin interfaces; implementations must be
  thread-safe (UniFFI may invoke them from worker threads).
- Decimal-string `u128` / `i128` / `i256` round-trip through Kotlin
  `BigInteger` via the bindgen.

## Usage sketch

```kotlin
import kotlinx.coroutines.runBlocking
import uniffi.moonproof.*

fun main() = runBlocking {
    println(moonproofVersion())
    println(proofVersions())

    val prover = Prover()
    val indexer = IndexerClient("http://localhost:8088")
    val block = indexer.block(null)

    val signer = object : SigningProvider {
        override fun sign(payload: SecretBytes): ByteArray =
            payload.expose().reversedArray()
    }
    val sigs = signPayloads(signer, listOf("intent_a".toByteArray(), "intent_b".toByteArray()))

    val ir = RuntimeIrHandle.fromPath("contract/runtime-ir.json")
    println(ir.contractMetadata().compilerVersion)
    println(ir.circuitSignatures().map { it.name })
}
```

## Regenerating

```sh
./scripts/generate-bindings.sh
```

That runs the workspace's pinned `uniffi-bindgen` companion binary in
`--library` mode against `target/debug/libmoonproof_ffi.so`, emits the
Kotlin module, and copies the cdylib alongside.

## Tests

```sh
./tests/bindings/kotlin/run.sh                    # smoke
./tests/bindings/kotlin/run-concurrent-signing.sh # RFC-mandated nonce-reuse
```

Both compile with `kotlinc`, run with `java`, and link JNA against the
copied cdylib. Exits non-zero on the first failed assertion.

## Distribution

Maven Central / AAR packaging is on the per-binding distribution
checklist in
[RFC 0001 §"Distribution"](../../docs/rfcs/0001-multi-language-ffi-bridges.md#distribution).
Until that lands, consumers vendor the generated module + cdylib
directly.

## License

MIT
