// swift-tools-version:5.9
import PackageDescription

// Standalone SwiftPM package for the moonproof-runtime-ffi binding.
// Consumed by user dapps via:
//
//     .package(
//         url: "git@github.com:salamaashoush/moonproof.git",
//         from: "0.1.0"
//     ),
//
// SwiftPM walks the repo for any directory containing a Package.swift
// and resolves dependencies against it — this file lives at
// `bindings/runtime-ffi/swift/Package.swift` so the consumer's
// dependency declaration must point at it explicitly via the
// `subdirectory` mechanism (or the user clones the repo and uses
// `.package(path: "../moonproof/bindings/runtime-ffi/swift")` for
// a local-mode workflow).
//
// The C target carries the modulemap + header + bundled cdylib;
// the Swift target wraps it. linkerSettings injects the linker
// search path and the rpath so the .so loads at runtime without
// LD_LIBRARY_PATH.
let package = Package(
    name: "MoonproofRuntimeFfi",
    platforms: [.macOS(.v13)],
    products: [
        .library(name: "MoonproofRuntimeFfi", targets: ["MoonproofRuntimeFfi"]),
    ],
    targets: [
        .target(
            name: "moonproof_runtime_ffiFFI",
            path: "Sources/moonproof_runtime_ffiFFI",
            sources: [],
            publicHeadersPath: "include",
            linkerSettings: [
                .unsafeFlags([
                    "-L", "Sources/moonproof_runtime_ffiFFI/lib",
                    "-Wl,-rpath,Sources/moonproof_runtime_ffiFFI/lib",
                ]),
                .linkedLibrary("moonproof_runtime_ffi"),
            ]
        ),
        .target(
            name: "MoonproofRuntimeFfi",
            dependencies: ["moonproof_runtime_ffiFFI"],
            path: "Sources/MoonproofRuntimeFfi"
        ),
    ]
)
