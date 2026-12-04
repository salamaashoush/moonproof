pluginManagement {
    repositories {
        gradlePluginPortal()
        mavenCentral()
    }
}

// The project name is the published artifactId: io.github.salamaashoush:moonproof. A
// consumer that includes this directory as a composite build gets its
// `io.github.salamaashoush:moonproof:<version>` dependency substituted by this project
// because group and name match.
rootProject.name = "moonproof"
