# moonproof-ffi (Swift / SwiftPM)

UniFFI bindings for [`moonproof-runtime`](../../../crates/runtime).
Mirrors `@moonproof/runtime` for Swift hosts.

Consumed by codegen-emitted contract clients via:

```swift
import Moonproof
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
lives at `bindings/ffi/swift/`. SwiftPM resolves git
dependencies pointing at a subdirectory by looking for the
`Package.swift` at the path the URL ends in — for the moonproof repo
that means a path-style dependency from a local checkout works
unconditionally, while remote git dependencies require SwiftPM 5.6+
to follow the subdirectory layout.

For local-mode the recommended form is:

```swift
.package(path: "../moonproof/bindings/ffi/swift"),
```

## Layout

- `Sources/Moonproof/Moonproof.swift` — the
  generated Swift bindings.
- `Sources/moonproofFFI/include/` — the modulemap +
  header pair the Swift module imports.
- `Sources/moonproofFFI/lib/libmoonproof_ffi.so` —
  the cdylib. Linked via `-L<path> -lmoonproof` and
  `-Wl,-rpath,<path>` from `linkerSettings`.

## Regenerating

```sh
bash scripts/generate-ffi-packages.sh
```

## Platforms

`linux-x86_64` only at the moment. Apple targets need cross-built
`.dylib` artifacts under the same `lib/` subdirectory plus a
matching modulemap.
