package com.moonproof

import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/**
 * Extracts the platform-matching `libmoonproof_ffi.{so,dylib,dll}`
 * from JAR resources to a temp directory and returns its absolute
 * path so [com.sun.jna.Native.register] can load it directly.
 *
 * The published JAR bundles every (os, arch) combo we ship under
 * `META-INF/native/<os>-<arch>/libmoonproof_ffi.<ext>`. The matrix
 * publish workflow builds one cdylib per target and stages it into
 * the JAR's resources before the final assembly.
 *
 * Falls back gracefully when the matching resource is not present in
 * the JAR — useful for the in-tree test runner under
 * `tests/bindings/kotlin/run.sh`, which loads the cdylib from
 * `bindings/kotlin/libmoonproof_ffi.so` via `java.library.path`. In
 * that case we just return the bare library name and let JNA's
 * standard search apply.
 *
 * Thread-safe; the extraction happens at most once per JVM via
 * double-checked locking on [extractedPath].
 */
object NativeLibraryLoader {
    @Volatile private var extractedPath: String? = null
    private val lock = Any()

    /**
     * Best-effort lookup that JNA's `findLibraryName` can use as a
     * drop-in replacement. Returns the absolute path of the
     * extracted cdylib if one is bundled in the JAR; otherwise
     * returns the bare library name (`"moonproof_ffi"`) for JNA to
     * resolve via `java.library.path` / `jna.library.path`.
     *
     * The first invocation does the extraction; subsequent
     * invocations return the cached path.
     */
    @JvmStatic
    fun extractAndReturnPath(componentName: String): String {
        val cached = extractedPath
        if (cached != null) return cached

        synchronized(lock) {
            val cachedAfterLock = extractedPath
            if (cachedAfterLock != null) return cachedAfterLock

            val (osArchDir, libFileName) = currentPlatform() ?: run {
                // Unrecognized OS/arch — let JNA try the standard
                // library-path lookup.
                extractedPath = componentName
                return componentName
            }

            val resourcePath = "/META-INF/native/$osArchDir/$libFileName"
            val stream = NativeLibraryLoader::class.java.getResourceAsStream(resourcePath)
                ?: run {
                    // Resource not present (e.g. running against a
                    // local cdylib in the in-tree test harness). Fall
                    // back to the bare library name; JNA's
                    // `java.library.path` resolver will pick it up
                    // from disk.
                    extractedPath = componentName
                    return componentName
                }

            val tempDir = Files.createTempDirectory("moonproof-native").toFile()
            tempDir.deleteOnExit()
            val tempFile = File(tempDir, libFileName)
            tempFile.deleteOnExit()
            stream.use { input ->
                Files.copy(input, tempFile.toPath(), StandardCopyOption.REPLACE_EXISTING)
            }

            val absolute = tempFile.absolutePath
            extractedPath = absolute
            absolute
        }
        return extractedPath!!
    }

    /**
     * Convenience for callers that prefer side-effecting
     * initialization. Equivalent to [extractAndReturnPath] but the
     * return value is dropped — the [extractedPath] cache is set so
     * a subsequent JNA call hits the warmed value.
     */
    @JvmStatic
    fun ensureLoaded() {
        extractAndReturnPath("moonproof_ffi")
    }

    private fun currentPlatform(): Pair<String, String>? {
        val osName = System.getProperty("os.name", "").lowercase()
        val osArch = System.getProperty("os.arch", "").lowercase()
        return when {
            osName.contains("linux") && (osArch == "amd64" || osArch == "x86_64") ->
                "linux-x86_64" to "libmoonproof_ffi.so"
            osName.contains("linux") && (osArch == "aarch64" || osArch == "arm64") ->
                "linux-aarch64" to "libmoonproof_ffi.so"
            (osName.contains("mac") || osName.contains("darwin")) &&
                (osArch == "x86_64" || osArch == "amd64") ->
                "darwin-x86_64" to "libmoonproof_ffi.dylib"
            (osName.contains("mac") || osName.contains("darwin")) &&
                (osArch == "aarch64" || osArch == "arm64") ->
                "darwin-arm64" to "libmoonproof_ffi.dylib"
            osName.contains("win") && (osArch == "amd64" || osArch == "x86_64") ->
                "win32-x86_64" to "moonproof_ffi.dll"
            osName.contains("win") && (osArch == "aarch64" || osArch == "arm64") ->
                "win32-aarch64" to "moonproof_ffi.dll"
            else -> null
        }
    }
}
