// Gradle build for the Kotlin moonproof-runtime-ffi binding.
//
// Produces a JAR that bundles the UniFFI-generated Kotlin module +
// the linux-x86_64 cdylib under `linux-x86_64/`. NativeLibraryLoader
// extracts the matching .so to a tempdir at runtime; the patched
// findLibraryName in the generated module returns the absolute
// extracted path so JNA loads it without LD_LIBRARY_PATH.
//
// Composite-build consumption from a user dapp:
//
//     // <dapp>/settings.gradle.kts
//     includeBuild("../moonproof/bindings/runtime-ffi/kotlin")
//
//     // <dapp>/build.gradle.kts
//     dependencies {
//         implementation("io.moonproof:runtime-ffi")
//     }

plugins {
    kotlin("jvm") version "2.0.21"
}

group = "io.moonproof"
version = "0.1.0"

repositories {
    mavenCentral()
}

dependencies {
    api("net.java.dev.jna:jna:5.14.0")
    api("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.9.0")
    implementation(kotlin("stdlib"))
}

kotlin {
    jvmToolchain(21)
}
