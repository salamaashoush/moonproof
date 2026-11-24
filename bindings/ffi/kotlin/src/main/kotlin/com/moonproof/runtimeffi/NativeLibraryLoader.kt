package com.moonproof.runtimeffi

import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/**
 * Extracts the platform-matching `libmoonproof_ffi.{so,dylib,dll}`
 * from JAR resources to a temp directory and returns its absolute
 * path. The patched `findLibraryName` in the generated UniFFI
 * Kotlin module calls this and forwards the path to JNA.
 *
 * Falls back to the bare library name when no matching resource
 * is bundled (e.g. running directly against the source tree with
 * the cdylib on `jna.library.path`).
 */
object NativeLibraryLoader {
    private const val LIBRARY_NAME = "moonproof_ffi"

    @Volatile private var extractedPath: String? = null
    private val lock = Any()

    @JvmStatic
    fun extractAndReturnPath(componentName: String): String {
        val cached = extractedPath
        if (cached != null) return cached

        synchronized(lock) {
            extractedPath?.let { return it }

            val (osArchDir, libFileName) = currentPlatform() ?: run {
                extractedPath = LIBRARY_NAME
                return LIBRARY_NAME
            }

            val resourcePath = "/$osArchDir/$libFileName"
            val stream = NativeLibraryLoader::class.java.getResourceAsStream(resourcePath)
                ?: run {
                    extractedPath = LIBRARY_NAME
                    return LIBRARY_NAME
                }

            val tempDir = Files.createTempDirectory("moonproof-ffi").toFile()
            tempDir.deleteOnExit()
            val tempFile = File(tempDir, libFileName)
            tempFile.deleteOnExit()
            stream.use { input ->
                Files.copy(input, tempFile.toPath(), StandardCopyOption.REPLACE_EXISTING)
            }
            extractedPath = tempFile.absolutePath
        }
        return extractedPath!!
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
            else -> null
        }
    }
}
