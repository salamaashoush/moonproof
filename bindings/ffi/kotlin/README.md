# `io.github.salamaashoush:moonproof` (Kotlin / JVM)

Native Rust Midnight SDK for Kotlin and JVM languages, bundling the idiomatic `io.moonproof` suspend/Flow facade alongside the UniFFI native library for every supported platform.

## Install

```kotlin
dependencies {
    implementation("io.github.salamaashoush:moonproof:X.Y.Z")
}
```

## Quickstart

```kotlin
import io.moonproof.*

suspend fun main() {
    simulator().use { chain ->
        val counter = chain.deploy(load("managed/counter"))
        counter.tx("increment")
        println("round = ${counter.readLong("round")}")
    }
}
```

One JAR from Maven Central serves Linux (`x86_64`, `aarch64`), macOS (`x86_64`, `arm64`), and Windows (`x86_64`). It carries each platform's cdylib as a resource under `<os>-<arch>/`; `NativeLibraryLoader` extracts the matching library for the running JVM to a temp directory automatically.

## Local development

```sh
scripts/generate-ffi-packages.sh
```

Include this directory as a composite build; Gradle substitutes it for the published coordinate:

```kotlin
// settings.gradle.kts
includeBuild("/path/to/moonproof/bindings/ffi/kotlin")
```

`build.gradle.kts`, `settings.gradle.kts`, `Moonproof.kt`, and `NativeLibraryLoader.kt` are tracked; the generated UniFFI module and `src/main/resources/` are generated on build.
