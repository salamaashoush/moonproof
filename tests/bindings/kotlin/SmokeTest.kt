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
// Built-in providers — constructor reachability + error surfaces.
// ---------------------------------------------------------------------------

private fun testFacadeWalletZeroKeys() {
    val provider = WalletProvider.statelessZeroKeys()
    val cpk = provider.coinPublicKey()
    val epk = provider.encryptionPublicKey()
    assertTrue("WalletProvider.statelessZeroKeys coin pk all-zero", cpk.bytes.all { it == 0.toByte() })
    assertTrue("WalletProvider.statelessZeroKeys enc pk all-zero", epk.bytes.all { it == 0.toByte() })
}

private fun testFacadeWalletWithKeys() {
    val cpk = ByteArray(32) { 0xAB.toByte() }
    val epk = ByteArray(32) { 0xCD.toByte() }
    val provider = WalletProvider.stateless(
        coinPublicKey = CoinPublicKey(cpk),
        encryptionPublicKey = EncPublicKey(epk),
    )
    assertTrue("FacadeWalletProvider preserves coin pk", provider.coinPublicKey().bytes.contentEquals(cpk))
    assertTrue("FacadeWalletProvider preserves enc pk", provider.encryptionPublicKey().bytes.contentEquals(epk))
}

private fun testFacadeWalletRejectsShortKey() {
    var caught = false
    try {
        WalletProvider.stateless(
            coinPublicKey = CoinPublicKey(ByteArray(4)),
            encryptionPublicKey = EncPublicKey(ByteArray(32)),
        )
    } catch (e: uniffi.moonproof.ContractRuntimeException.Runtime) {
        caught = true
    }
    assertTrue("FacadeWalletProvider rejects 4-byte coin pk", caught)
}

private fun testFilesystemZkConfigRoot() {
    val provider = ZkConfigProvider.filesystem("/tmp/moonproof-test-fixture")
    assertTrue(
        "ZkConfigProvider.filesystem round-trips root",
        provider.root() == "/tmp/moonproof-test-fixture",
    )
}

private fun testInMemoryPrivateStateConstructs() {
    val provider = PrivateStateProvider.inMemory()
    assertTrue("PrivateStateProvider.inMemory() succeeds", provider != null)
}

private fun testIndexerPublicDataConstructs() {
    val provider = PublicDataProvider.indexer("http://127.0.0.1:65535")
    assertTrue("PublicDataProvider.indexer() succeeds", provider != null)
}

private fun testIndexerPublicDataRejectsBadUrl() {
    var caught = false
    try {
        PublicDataProvider.indexer("not a url")
    } catch (e: IndexerException.Http) {
        caught = true
    } catch (e: Exception) {
        if (e.message?.contains("invalid") == true) caught = true
    }
    assertTrue("IndexerPublicDataProvider rejects garbage URL", caught)
}

private fun testBuilderRejectsEmpty() = runBlocking {
    val builder = ContractProvidersBuilder()
    var caught = false
    try {
        builder.build()
    } catch (e: uniffi.moonproof.BuildException.MissingSlot) {
        caught = true
        assertTrue(
            "Builder error names the missing private_state slot",
            e.slot == "private_state",
        )
    } catch (e: Exception) {
        if (e.message?.contains("private_state") == true) caught = true
    }
    assertTrue("Empty builder.build() raises", caught)
}

private fun testTestkitChain() {
    val fixture = System.getenv("MOONPROOF_COUNTER_IR_FIXTURE")
        ?: "crates/runtime-ir/tests/fixtures/counter.cbor"
    val ir = java.io.File(fixture).readBytes()
    val artifact = artifactFromBytes("counter", ir, emptyMap())
    assertEquals("artifact.name", artifact.name(), "counter")
    assertTrue("artifact.circuits has increment", artifact.circuits().contains("increment"))

    val chain = simulator()
    assertEquals("chain.kind", chain.kind(), "simulator")
    assertEquals("nightToken length", nightToken().length, 64)

    val counter = chain.deployArtifact(artifact)
    assertEquals("initial round", counter.read("round"), RuntimeValue.Int("0"))

    val receipt = counter.tx("increment", emptyList())
    assertEquals("simulator receipt txHash is null", receipt.txHash(), null)
    assertEquals("round after increment", counter.read("round"), RuntimeValue.Int("1"))

    val snap = chain.snapshot()
    val bob = counter.asAccount("bob")
    assertEquals("bob account name", bob.account().name, "bob")
    bob.call("increment", emptyList())
    assertEquals("round after bob", counter.read("round"), RuntimeValue.Int("2"))

    chain.revert(snap)
    assertEquals("round after revert", counter.read("round"), RuntimeValue.Int("1"))

    val batch = chain.beginBatch()
    counter.callInBatch(batch, "increment", emptyList())
    chain.commitBatch(batch)
    assertEquals("round after batch", counter.read("round"), RuntimeValue.Int("2"))

    val alice = chain.holderForAccount("alice")
    chain.fund(alice, "500", null)
    assertEquals("alice balance", chain.balance(alice, null), "500")

    val t0 = chain.now()
    chain.advance(60u)
    assertEquals("clock advanced by 60s", chain.now(), t0 + 60u)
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
    testFacadeWalletZeroKeys()
    testFacadeWalletWithKeys()
    testFacadeWalletRejectsShortKey()
    testFilesystemZkConfigRoot()
    testInMemoryPrivateStateConstructs()
    testIndexerPublicDataConstructs()
    testIndexerPublicDataRejectsBadUrl()
    testBuilderRejectsEmpty()
    testTestkitChain()

    println()
    if (failures == 0) {
        println("ALL TESTS PASSED")
        exitProcess(0)
    } else {
        println("$failures TEST(S) FAILED")
        exitProcess(1)
    }
}
