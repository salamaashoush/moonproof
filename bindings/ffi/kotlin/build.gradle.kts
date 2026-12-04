// Gradle build for the Kotlin/JVM Moonproof SDK, published to Maven
// Central as io.github.salamaashoush:moonproof.
//
// The JAR bundles the idiomatic `io.moonproof` facade, the UniFFI-generated
// module, and one cdylib per platform under src/main/resources/<os>-<arch>/,
// the directories NativeLibraryLoader.currentPlatform() looks up. The loader
// extracts the matching library at runtime and the patched findLibraryName in
// the generated module hands its absolute path to JNA.
//
// Consumers depend on the published coordinate. To build against a
// locally generated binding instead, include this directory as a
// composite build; Gradle substitutes it for the coordinate:
//
//     // <dapp>/settings.gradle.kts
//     includeBuild("/path/to/moonproof/bindings/ffi/kotlin")

import com.vanniktech.maven.publish.JavadocJar
import com.vanniktech.maven.publish.KotlinJvm
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    kotlin("jvm") version "2.1.20"
    id("com.vanniktech.maven.publish") version "0.35.0"
}

group = "io.github.salamaashoush"
version = "0.2.1"

repositories {
    mavenCentral()
}

dependencies {
    api("net.java.dev.jna:jna:5.14.0")
    api("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.9.0")
    implementation(kotlin("stdlib"))
    testImplementation(kotlin("test"))
}

tasks.test {
    useJUnitPlatform()
}

java {
    sourceCompatibility = JavaVersion.VERSION_21
    targetCompatibility = JavaVersion.VERSION_21
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_21)
    }
}

mavenPublishing {
    configure(KotlinJvm(javadocJar = JavadocJar.Empty(), sourcesJar = true))
    publishToMavenCentral(automaticRelease = true)
    signAllPublications()

    pom {
        name.set("Moonproof")
        description.set("Native Rust Midnight SDK for Kotlin/JVM: in-process Compact simulator, chain/wallet/prover/indexer client, typed contract lifecycle, and off-chain cryptography.")
        url.set("https://github.com/salamaashoush/moonproof")
        licenses {
            license {
                name.set("MIT")
                url.set("https://opensource.org/license/mit")
            }
            license {
                name.set("Apache-2.0")
                url.set("https://www.apache.org/licenses/LICENSE-2.0.txt")
            }
        }
        developers {
            developer {
                id.set("salamaashoush")
                name.set("Salama Ashoush")
                url.set("https://github.com/salamaashoush")
            }
        }
        scm {
            url.set("https://github.com/salamaashoush/moonproof")
            connection.set("scm:git:https://github.com/salamaashoush/moonproof.git")
            developerConnection.set("scm:git:ssh://git@github.com/salamaashoush/moonproof.git")
        }
    }
}
