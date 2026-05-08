// Standalone Gradle project for the moonproof-runtime-ffi Kotlin
// binding. Consumed by user dapps via composite build:
//
//     // <user-dapp>/settings.gradle.kts
//     includeBuild("../moonproof/bindings/runtime-ffi/kotlin")
//
//     // <user-dapp>/build.gradle.kts
//     dependencies {
//         implementation("io.moonproof:runtime-ffi")
//     }
//
// Gradle resolves the implementation coordinate by matching `group`
// + `artifactId` against the included build's project metadata.

// Project name = published artifactId, so the consumer's
// `implementation("io.moonproof:runtime-ffi")` matches `group:name`
// during composite-build dependency substitution.
rootProject.name = "runtime-ffi"
