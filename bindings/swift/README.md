# Swift bindings for Moonproof

Generated artifacts for the Swift host language. Source of truth lives
in [`crates/ffi-uniffi`](../../crates/ffi-uniffi); this directory only
holds generated output and host-language-only scaffolding.

Produced from [RFC 0001 — Multi-language FFI
bridges](../../docs/rfcs/0001-multi-language-ffi-bridges.md). The same
proc-macro-declared FFI surface drives every other binding (Python,
Kotlin, Go, .NET, …); behavior is identical across hosts and verified
by a cross-binding contract suite.

## Layout

```
bindings/swift/
├── libmoonproof_ffi.so       (cdylib copied next to the module)
├── moonproof.swift           (generated bindings — `import moonproof`)
├── moonproofFFI.h            (C header for the Swift bridge)
└── moonproofFFI.modulemap    (Swift modulemap for the C header)
```

## Surface

The full FFI surface is enumerated in
[`crates/ffi-uniffi/README.md`](../../crates/ffi-uniffi/README.md).
A few Swift-specific notes:

- Async functions are `async throws` — call them from any
  `Task { … }` or `async let` context.
- Errors are typed Swift enums (`ProverError`, `WalletError`,
  `IndexerError`, `RuntimeError`, `SigningError`, `NodeClientError`),
  one variant per Rust error variant.
- Callback interfaces are Swift protocols. Implementations need
  `@unchecked Sendable` (or a manual `Sendable` conformance) because
  UniFFI's Schnorr-nonce-reuse defense requires `Send + Sync` on the
  Rust side — see the existing test fixtures under
  `tests/bindings/swift/` for the canonical pattern.
- Decimal-string `u128` / `i128` / `i256` round-trip through Swift
  `Decimal` or `String`; pick whichever the host code path expects.

## Usage sketch

```swift
import Foundation
import moonproof

print(moonproofVersion())
print(proofVersions())

let prover = try Prover()
let indexer = try IndexerClient(baseUrl: "http://localhost:8088")

Task {
    let block = try await indexer.block(offset: nil)

    final class HardwareWalletSigner: SigningProvider, @unchecked Sendable {
        func sign(payload: SecretBytes) throws -> Data {
            return Data(payload.expose().reversed())
        }
    }
    let signer = HardwareWalletSigner()
    let sigs = try await signPayloads(provider: signer,
                                      payloads: [Data("intent_a".utf8),
                                                 Data("intent_b".utf8)])

    let ir = try RuntimeIrHandle.fromPath(path: "contract/runtime-ir.json")
    print(ir.contractMetadata().compilerVersion)
    print(try ir.circuitSignatures().map { $0.name })
}
```

## Regenerating

```sh
./scripts/generate-bindings.sh
```

Generates the `.swift` + `*FFI.h` + `*FFI.modulemap` triple via the
workspace's pinned `uniffi-bindgen` companion binary, then copies the
cdylib alongside.

## Tests

```sh
./tests/bindings/swift/run.sh                    # smoke
./tests/bindings/swift/run-concurrent-signing.sh # RFC-mandated nonce-reuse
```

Both compile with the `swift` driver against the generated module +
modulemap, link the cdylib, and exit non-zero on the first failed
assertion.

> **Linux note.** The driver script wires up a one-time
> `libncursesw.so.6 → libncurses.so.6` shim (Swift 6 on Ubuntu links
> against `libncurses.so.6` while the system ships `libncursesw.so.6`).
> The shim is created automatically; nothing to do manually.

## Distribution

`Package.swift` + `xcframework` are on the per-binding distribution
checklist in
[RFC 0001 §"Distribution"](../../docs/rfcs/0001-multi-language-ffi-bridges.md#distribution).
Until that lands, consumers vendor the generated artifacts directly.

## License

MIT
