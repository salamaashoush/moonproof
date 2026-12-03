// swift-tools-version:5.9
import Foundation
import PackageDescription

// SwiftPM package over a locally generated moonproof-ffi binding
// (scripts/generate-ffi-packages.sh). Released versions are consumed
// from the moonproof-swift package instead; see README.md.
//
// SwiftPM resolves relative unsafeFlags against the consumer's working
// directory, not this package's, so the library directory is made
// absolute from #filePath for both -L and the rpath.
let here = URL(fileURLWithPath: #filePath).deletingLastPathComponent().path
let libDir = "\(here)/Sources/moonproofFFI/lib"

let package = Package(
    name: "Moonproof",
    platforms: [.macOS(.v13)],
    products: [
        .library(name: "Moonproof", targets: ["Moonproof"]),
    ],
    targets: [
        .systemLibrary(
            name: "moonproofFFI",
            path: "Sources/moonproofFFI/include"
        ),
        .target(
            name: "Moonproof",
            dependencies: ["moonproofFFI"],
            path: "Sources/Moonproof",
            linkerSettings: [
                .linkedLibrary("moonproof_ffi"),
                .unsafeFlags([
                    "-L", libDir,
                    "-Xlinker", "-rpath",
                    "-Xlinker", libDir,
                ]),
            ]
        ),
        .testTarget(
            name: "MoonproofTests",
            dependencies: ["Moonproof"],
            path: "Tests/MoonproofTests"
        ),
    ]
)
