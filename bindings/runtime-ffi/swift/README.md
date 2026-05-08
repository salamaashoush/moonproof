# moonproof-runtime-ffi (Swift / SwiftPM)

UniFFI bindings for [`moonproof-runtime`](../../../crates/runtime).
Mirrors `@moonproof/runtime` for Swift hosts.

Consumed by codegen-emitted contract clients via:

```swift
import MoonproofRuntimeFfi
let executable = try IrExecutable.fromCborSlice(/* ... */)
```

## Install

```swift
// Package.swift
.package(
    url: "git@github.com:salamaashoush/moonproof.git",
    from: "0.1.0"
),
```

The repo root is not itself a SwiftPM package; this `Package.swift`
lives at `bindings/runtime-ffi/swift/`. SwiftPM resolves git
dependencies pointing at a subdirectory by looking for the
`Package.swift` at the path the URL ends in — for the moonproof repo
that means a path-style dependency from a local checkout works
unconditionally, while remote git dependencies require SwiftPM 5.6+
to follow the subdirectory layout.

For local-mode the recommended form is:

```swift
.package(path: "../moonproof/bindings/runtime-ffi/swift"),
```

## Layout

- `Sources/MoonproofRuntimeFfi/MoonproofRuntimeFfi.swift` — the
  generated Swift bindings.
- `Sources/moonproof_runtime_ffiFFI/include/` — the modulemap +
  header pair the Swift module imports.
- `Sources/moonproof_runtime_ffiFFI/lib/libmoonproof_runtime_ffi.so` —
  the cdylib. Linked via `-L<path> -lmoonproof_runtime_ffi` and
  `-Wl,-rpath,<path>` from `linkerSettings`.

## Regenerating

```sh
bash scripts/generate-runtime-ffi-bindings.sh
```

## Platforms

`linux-x86_64` only at the moment. Apple targets need cross-built
`.dylib` artifacts under the same `lib/` subdirectory plus a
matching modulemap.
