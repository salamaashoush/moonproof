# Moonproof (Swift)

UniFFI bindings of [`moonproof-ffi`](../../../crates/ffi) for Swift.

```swift
import Moonproof
let executable = try IrExecutable.fromCborSlice(cbor, witnesses)
```

## Install

```swift
.package(url: "https://github.com/salamaashoush/moonproof-swift.git", exact: "X.Y.Z"),
```

The released package is macOS only (x86_64 and arm64, macOS 11+): its
`moonproofFFI` target is an xcframework of the static library, attached
to the moonproof GitHub Release and pinned by checksum in the package
manifest. `release/Package.swift.in` is that manifest; the release
workflow fills in the URL and checksum and commits it with the
generated `Moonproof.swift` to `moonproof-swift`.

## Local package

```sh
scripts/generate-ffi-packages.sh
```

```swift
.package(name: "Moonproof", path: "/path/to/moonproof/bindings/ffi/swift"),
```

The local package links the generated cdylib for the host, so it also
works on Linux. Its `Package.swift` and `release/` are tracked;
`Sources/` is generated.
