// swift-tools-version: 5.9
//
// Swift Package Manager manifest for the Moonproof Kotlin/Swift FFI.
//
// Distribution model: pre-built `.xcframework` hosted on GitHub
// Releases. Each release of Moonproof attaches a single
// `moonproof.xcframework.zip` containing static libraries for every
// supported Apple target (macOS x86_64 + arm64, optionally iOS).
//
// Both `url` and `checksum` below are placeholders that the
// `.github/workflows/publish-swift.yml` workflow rewrites on each
// tag push:
//   1. Build the .xcframework via `scripts/build-swift-xcframework.sh`.
//   2. Upload the zip as a GitHub Release asset.
//   3. Compute the SPM checksum (`swift package compute-checksum`).
//   4. Rewrite this file's binaryTarget(url:, checksum:) and commit
//      onto the tag. SPM consumers fetch the manifest at the tag,
//      see the right URL + checksum, and resolve transparently.
//
// Local Xcode / `swift build` consumption while iterating on the
// binding outside CI: replace the `binaryTarget(url:, checksum:)`
// stanza with `binaryTarget(name: "moonproofFFI", path:
// "build/swift-xcframework/moonproof.xcframework")` and rebuild.

import PackageDescription

let package = Package(
    name: "Moonproof",
    platforms: [
        .macOS(.v11),
    ],
    products: [
        .library(
            name: "Moonproof",
            targets: ["Moonproof"]
        ),
    ],
    targets: [
        .target(
            name: "Moonproof",
            dependencies: ["moonproofFFI"],
            path: "bindings/swift",
            sources: ["moonproof.swift"]
        ),
        .binaryTarget(
            name: "moonproofFFI",
            url: "https://github.com/salamaashoush/moonproof/releases/download/v0.0.0/moonproof.xcframework.zip",
            checksum: "0000000000000000000000000000000000000000000000000000000000000000"
        ),
    ]
)
