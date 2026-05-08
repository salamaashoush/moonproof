// swift-tools-version:5.9
import Foundation
import PackageDescription

// Standalone SwiftPM package for the moonproof-runtime-ffi binding.
// Consumed by user dapps via a path dependency to a local moonproof
// checkout — the moonproof repo is private and SwiftPM 5.9 has no
// clean subdirectory-of-monorepo shape for git remotes.
//
// The C target carries the modulemap + header + bundled cdylib;
// the Swift target wraps it. SwiftPM's linkerSettings.unsafeFlags
// resolves relative paths against the consumer's working directory
// (not the package's directory), so we compute an absolute path
// from #file at manifest evaluation time and bake it into both
// `-L` and `-rpath`. That way `swift run` from the consumer's
// directory still finds the .so without LD_LIBRARY_PATH.
let here = URL(fileURLWithPath: #file).deletingLastPathComponent().path
let libDir = "\(here)/Sources/moonproof_runtime_ffiFFI/lib"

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
                    "-L", libDir,
                    "-Xlinker", "-rpath",
                    "-Xlinker", libDir,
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
