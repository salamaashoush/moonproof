// Gradle build for the Kotlin (JVM) Moonproof binding.
//
// Produces a fat JAR that bundles the Kotlin sources + UniFFI
// generated bindings + every supported (os, arch) cdylib under
// META-INF/native/. NativeLibraryLoader extracts the matching
// cdylib at runtime so users get a single Maven coordinate that
// works on every platform we ship.
//
// AAR (Android Archive) is intentionally NOT produced here. The
// Rust workspace doesn't currently target Android (NDK toolchains
// + android-{x86_64,arm64,armv7,i686} triples not in mise.toml), so
// the Android build path would require workspace-level changes to
// land first. Once those targets are in place, an `androidLibrary`
// sourceset can be added with the same NativeLibraryLoader pattern.
//
// Local development:
//   ./gradlew assemble        # build JAR under build/libs/
//   ./gradlew publishToMavenLocal
//
// CI publish:
//   ./gradlew publishAllPublicationsToMavenCentralRepository
// (driven by `.github/workflows/publish-kotlin.yml`)

import org.gradle.api.tasks.bundling.Jar

plugins {
    kotlin("jvm") version "2.0.21"
    `maven-publish`
    signing
}

group = "io.github.salamaashoush.moonproof"
version = providers.environmentVariable("MOONPROOF_VERSION").orElse("0.0.0-SNAPSHOT").get()

repositories {
    mavenCentral()
}

// ---------------------------------------------------------------------------
// Source layout
// ---------------------------------------------------------------------------
// The UniFFI-generated `moonproof.kt` lives at
// `bindings/kotlin/uniffi/moonproof/moonproof.kt` (untouched by the
// Gradle build — `scripts/generate-bindings.sh` writes it there).
//
// The hand-written NativeLibraryLoader lives at
// `bindings/kotlin/src/main/kotlin/com/moonproof/`. Both directories
// are wired into the `main` source set.
//
// The Gradle build also runs a Filter step that rewrites the
// generated `findLibraryName` function to call NativeLibraryLoader
// — this is the single point of intervention that makes the fat
// JAR self-loading. See `patchUniffiFindLibraryName` task below.
sourceSets {
    main {
        kotlin {
            srcDir(layout.buildDirectory.dir("patched-kotlin/uniffi"))
        }
    }
}

dependencies {
    implementation("net.java.dev.jna:jna:5.14.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.9.0")
    implementation(kotlin("stdlib"))
}

kotlin {
    jvmToolchain(21)
}

// ---------------------------------------------------------------------------
// Patch the UniFFI-generated findLibraryName to call NativeLibraryLoader.
// ---------------------------------------------------------------------------
// The default body returns the bare library name `"moonproof_sdk_ffi"`,
// which works for the in-tree test harness (java.library.path
// points at bindings/kotlin/) but won't work for a Maven-Central JAR
// where the cdylib lives under JAR resources. We rewrite that single
// line to delegate to NativeLibraryLoader, which extracts the
// platform-matching cdylib from JAR resources to a temp file and
// returns the absolute path.
//
// The substitution is safe because:
// - The original line is unique in the generated file (regex match).
// - NativeLibraryLoader.extractAndReturnPath falls back to the bare
//   name when the resource isn't found in the JAR, preserving the
//   in-tree test harness's behaviour.
val patchUniffiFindLibraryName = tasks.register<Copy>("patchUniffiFindLibraryName") {
    from(layout.projectDirectory.dir("uniffi"))
    into(layout.buildDirectory.dir("patched-kotlin/uniffi"))
    filter { line ->
        if (line.trim() == "return \"moonproof_sdk_ffi\"") {
            "    return com.moonproof.NativeLibraryLoader.extractAndReturnPath(componentName)"
        } else {
            line
        }
    }
}

tasks.named("compileKotlin") {
    dependsOn(patchUniffiFindLibraryName)
}

// ---------------------------------------------------------------------------
// Bundle native cdylibs from build/native-staging/<os>-<arch>/
// ---------------------------------------------------------------------------
// The publish workflow drops platform-built cdylibs under
// `build/native-staging/<os>-<arch>/` before invoking Gradle. We
// repackage them under the JAR's META-INF/native/<os>-<arch>/ path,
// matching what NativeLibraryLoader looks up at runtime.
//
// Local Gradle invocations (developer machines, the in-tree test
// harness) typically have ZERO directories under native-staging —
// the resulting JAR ships without bundled cdylibs and falls back to
// the standard java.library.path resolution. Useful for testing the
// Kotlin source surface without building a release JAR.
val bundleNativeLibraries = tasks.register<Sync>("bundleNativeLibraries") {
    val stagingRoot = layout.projectDirectory.dir("build/native-staging")
    from(stagingRoot)
    into(layout.buildDirectory.dir("resources/main/META-INF/native"))
    // Skip if the staging directory is missing — Sync.from(non-existing)
    // is a no-op, but we want a clear log line either way.
    doFirst {
        val stagingDir = stagingRoot.asFile
        if (!stagingDir.exists() || stagingDir.list().isNullOrEmpty()) {
            logger.lifecycle("bundleNativeLibraries: no cdylibs under build/native-staging — JAR will not bundle natives")
        } else {
            logger.lifecycle("bundleNativeLibraries: bundling natives from ${stagingDir.absolutePath}")
        }
    }
}

tasks.named<ProcessResources>("processResources") {
    dependsOn(bundleNativeLibraries)
}

// ---------------------------------------------------------------------------
// Source jar + javadoc jar — required by Maven Central.
// ---------------------------------------------------------------------------
java {
    withSourcesJar()
    // No real Javadoc; ship an empty doc jar to satisfy Maven Central's
    // requirement. The actual API surface is enumerated in the
    // crates/sdk-ffi/README.md audit-surface document.
    withJavadocJar()
}

// ---------------------------------------------------------------------------
// Maven Central publication.
// ---------------------------------------------------------------------------
publishing {
    publications {
        create<MavenPublication>("mavenJava") {
            from(components["java"])
            artifactId = "moonproof"

            pom {
                name.set("Moonproof")
                description.set("Kotlin/JVM bindings for the Moonproof Midnight ZK toolkit.")
                url.set("https://github.com/salamaashoush/moonproof")
                licenses {
                    license {
                        name.set("MIT")
                        url.set("https://opensource.org/license/mit")
                    }
                }
                developers {
                    developer {
                        id.set("salamaashoush")
                        name.set("Salama Ashoush")
                    }
                }
                scm {
                    url.set("https://github.com/salamaashoush/moonproof")
                    connection.set("scm:git:git://github.com/salamaashoush/moonproof.git")
                    developerConnection.set("scm:git:ssh://git@github.com/salamaashoush/moonproof.git")
                }
            }
        }
    }
    repositories {
        maven {
            name = "MavenCentral"
            // Sonatype OSSRH staging URL. The publish workflow runs
            // `nexus-staging-maven-plugin`-style steps via the
            // `gradle-nexus.publish-plugin` once we wire it; for now
            // we publish to staging and let the user promote via the
            // Sonatype web UI.
            val releasesUrl = "https://s01.oss.sonatype.org/service/local/staging/deploy/maven2/"
            val snapshotsUrl = "https://s01.oss.sonatype.org/content/repositories/snapshots/"
            url = uri(if (version.toString().endsWith("SNAPSHOT")) snapshotsUrl else releasesUrl)
            credentials {
                username = providers.environmentVariable("MAVEN_CENTRAL_USERNAME").orNull
                password = providers.environmentVariable("MAVEN_CENTRAL_PASSWORD").orNull
            }
        }
    }
}

// ---------------------------------------------------------------------------
// GPG signing — required by Maven Central.
// ---------------------------------------------------------------------------
signing {
    val signingKey = providers.environmentVariable("MAVEN_CENTRAL_GPG_KEY").orNull
    val signingPassword = providers.environmentVariable("MAVEN_CENTRAL_GPG_PASSPHRASE").orNull
    if (signingKey != null && signingPassword != null) {
        useInMemoryPgpKeys(signingKey, signingPassword)
        sign(publishing.publications["mavenJava"])
    } else {
        logger.lifecycle("signing: MAVEN_CENTRAL_GPG_KEY / _PASSPHRASE not set — skipping (local build only)")
    }
}
