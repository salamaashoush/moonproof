// Smoke test for the Moonproof Kotlin binding.
//
// Mirrors `tests/bindings/python/test_smoke.py` — every UDL surface
// exercised once, plus the SigningProvider callback. Run via
// `tests/bindings/kotlin/run.sh` (compiles with kotlinc, runs with java,
// links JNA + the generated module).
//
// Failures propagate via a non-zero exit code; assertions are
// hand-rolled so we don't pull in JUnit just for a smoke test.

package moonproof.tests

import kotlinx.coroutines.runBlocking
import uniffi.moonproof.*
import kotlin.system.exitProcess

private var failures = 0

private fun assertTrue(name: String, condition: Boolean, detail: String = "") {
    if (condition) {
        println("ok    $name")
    } else {
        println("FAIL  $name${if (detail.isNotEmpty()) " — $detail" else ""}")
        failures += 1
    }
}

private fun <T> assertEquals(name: String, actual: T, expected: T) =
    assertTrue(name, actual == expected, "expected $expected, got $actual")

// ---------------------------------------------------------------------------
// Namespace functions
// ---------------------------------------------------------------------------

private fun testNamespaceFunctions() {
    val v = moonproofVersion()
    assertTrue("moonproofVersion returns non-empty string", v.isNotEmpty(), "got: '$v'")
    assertTrue("moonproofVersion contains a digit", v.any { it.isDigit() }, "got: '$v'")
    assertTrue("proofVersions contains V2", proofVersions().contains("V2"))
}

// ---------------------------------------------------------------------------
// SecretBytes
// ---------------------------------------------------------------------------

private fun testSecretBytesRoundTrip() {
    val sb = SecretBytes.fromPlaintext("hello secret".toByteArray())
    assertEquals("SecretBytes.len", sb.len(), 12u)
    assertEquals("SecretBytes.isEmpty=false", sb.isEmpty(), false)
    assertEquals("SecretBytes.expose", String(sb.expose()), "hello secret")
}

private fun testSecretBytesEmpty() {
    val sb = SecretBytes.fromPlaintext(ByteArray(0))
    assertEquals("empty SecretBytes.len", sb.len(), 0u)
    assertEquals("empty SecretBytes.isEmpty=true", sb.isEmpty(), true)
    assertEquals("empty SecretBytes.expose", sb.expose().size, 0)
}

// ---------------------------------------------------------------------------
// Prover
// ---------------------------------------------------------------------------

private fun testProverRejectsBadJson() {
    val prover = Prover()
    var caught = false
    try {
        prover.circuitK("not valid json")
    } catch (e: ProverException.ZkirParse) {
        caught = true
        assertTrue("ProverException.ZkirParse carries a message", e.message?.isNotEmpty() ?: false)
    }
    assertTrue("circuitK with garbage throws ZkirParse", caught)
}

// ---------------------------------------------------------------------------
// SigningProvider callback — host implements, Rust calls.
// ---------------------------------------------------------------------------

private class CountingProvider : SigningProvider {
    var calls = 0

    override fun sign(payload: SecretBytes): ByteArray {
        synchronized(this) { calls += 1 }
        return payload.expose().reversedArray()
    }
}

private class RefusingProvider : SigningProvider {
    override fun sign(payload: SecretBytes): ByteArray {
        throw SigningException.Refused("user said no")
    }
}

private fun testSignPayloadsHappyPath() = runBlocking {
    val provider = CountingProvider()
    val payloads = listOf("alpha".toByteArray(), "bravo".toByteArray(), "charlie".toByteArray())
    val signatures = signPayloads(provider, payloads)
    assertEquals("signPayloads returns one sig per payload", signatures.size, 3)
    assertEquals("first signature reverses 'alpha'", String(signatures[0]), "ahpla")
    assertEquals("second signature reverses 'bravo'", String(signatures[1]), "ovarb")
    assertEquals("third signature reverses 'charlie'", String(signatures[2]), "eilrahc")
    assertEquals("provider observed 3 calls", provider.calls, 3)
}

private fun testSignPayloadsRefusalPropagates() = runBlocking {
    var caught = false
    try {
        signPayloads(RefusingProvider(), listOf("x".toByteArray()))
    } catch (e: SigningException.Refused) {
        caught = true
        assertTrue("Refused exception carries a message", (e.message ?: "").isNotEmpty())
    }
    assertTrue("RefusingProvider raises SigningException.Refused", caught)
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------

fun main() {
    testNamespaceFunctions()
    testSecretBytesRoundTrip()
    testSecretBytesEmpty()
    testProverRejectsBadJson()
    testSignPayloadsHappyPath()
    testSignPayloadsRefusalPropagates()

    println()
    if (failures == 0) {
        println("ALL TESTS PASSED")
        exitProcess(0)
    } else {
        println("$failures TEST(S) FAILED")
        exitProcess(1)
    }
}
