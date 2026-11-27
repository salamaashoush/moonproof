// Gradle build for the Kotlin moonproof-ffi binding, published to Maven
// Central as io.moonproof:ffi.
//
// The JAR bundles the UniFFI-generated module and one cdylib per
// platform under src/main/resources/<os>-<arch>/, the directories
// NativeLibraryLoader.currentPlatform() looks up. The loader extracts
// the matching library at runtime and the patched findLibraryName in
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
        name.set("moonproof-ffi")
        description.set("UniFFI bindings for Moonproof: IR-driven contract executor, RuntimeValue marshaling, ledger readers, providers, wallet and contract lifecycle.")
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
