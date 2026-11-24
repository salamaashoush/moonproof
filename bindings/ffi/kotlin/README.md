# io.moonproof:ffi (Kotlin / JVM)

UniFFI bindings of [`moonproof-ffi`](../../../crates/ffi) for Kotlin
and other JVM languages.

```kotlin
import uniffi.moonproof.ContractStateHandle
import uniffi.moonproof.IrExecutable
```

## Install

```kotlin
dependencies {
    implementation("io.moonproof:ffi:X.Y.Z")
}
```

One JAR from Maven Central serves linux x86_64 and aarch64, macOS
x86_64 and arm64 and windows x86_64. It carries each platform's cdylib
as a resource under `<os>-<arch>/` (`linux-x86_64`, `linux-aarch64`,
`darwin-x86_64`, `darwin-arm64`, `win32-x86_64`).
`NativeLibraryLoader` extracts the one for the running JVM to a temp
directory, and the generated module's `findLibraryName`, patched at
generation time, hands its absolute path to JNA.

## Local package

```sh
scripts/generate-ffi-packages.sh
```

Include this directory as a composite build; Gradle substitutes it for
the published coordinate:

```kotlin
// settings.gradle.kts
includeBuild("/path/to/moonproof/bindings/ffi/kotlin")
```

`build.gradle.kts`, `settings.gradle.kts` and `NativeLibraryLoader.kt`
are tracked; the generated module and `src/main/resources/` are not.
