// Standalone Gradle project for the moonproof-ffi Kotlin
// binding. Consumed by user dapps via composite build:
//
//     // <user-dapp>/settings.gradle.kts
//     includeBuild("../moonproof/bindings/ffi/kotlin")
//
//     // <user-dapp>/build.gradle.kts
//     dependencies {
//         implementation("io.moonproof:ffi")
//     }
//
// Gradle resolves the implementation coordinate by matching `group`
// + `artifactId` against the included build's project metadata.

// Project name = published artifactId, so the consumer's
// `implementation("io.moonproof:ffi")` matches `group:name`
// during composite-build dependency substitution.
rootProject.name = "ffi"
