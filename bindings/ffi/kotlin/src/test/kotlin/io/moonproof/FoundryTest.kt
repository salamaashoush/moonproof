package io.moonproof

import kotlinx.coroutines.runBlocking
import uniffi.moonproof.Artifact
import uniffi.moonproof.RuntimeValue
import uniffi.moonproof.WitnessInvocation
import uniffi.moonproof.Witnesses
import java.io.File
import java.math.BigInteger
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

class FoundryTest {
    private val repoRoot: File by lazy {
        var dir: File? = File(".").canonicalFile
        while (dir != null) {
            if (File(dir, "crates/test-fixtures/contracts").isDirectory) {
                return@lazy dir
            }
            dir = dir.parentFile
        }
        error("Could not locate moonproof repo root containing crates/test-fixtures/contracts")
    }

    private fun fixtureArtifact(name: String): Artifact {
        val dir = File(repoRoot, "crates/test-fixtures/contracts/$name")
        require(dir.isDirectory) { "Missing fixture directory: ${dir.absolutePath}" }
        return load(dir.absolutePath)
    }

    private fun shieldedVaultArtifact(): Artifact {
        val file = File(repoRoot, "crates/zkir-compiler/tests/fixtures/pact_shielded_vault.mpir")
        require(file.isFile) { "Missing fixture file: ${file.absolutePath}" }
        return artifactFromBytes("shielded_vault", file.readBytes())
    }

    private fun hexToBytes(hex: String): ByteArray {
        require(hex.length % 2 == 0) { "Odd-length hex string" }
        return ByteArray(hex.length / 2) { i ->
            hex.substring(i * 2, i * 2 + 2).toInt(16).toByte()
        }
    }

    private fun contractRef(addressHex: String): Map<String, Any?> =
        mapOf("bytes" to hexToBytes(addressHex))

    private fun dummyShieldedCoin(value: Long): Map<String, Any?> = mapOf(
        "nonce" to ByteArray(32) { 0x11 },
        "color" to ByteArray(32) { 0x22 },
        "value" to value,
    )

    private fun incrementingWitness(expectedName: String): Witnesses = object : Witnesses {
        override fun invoke(
            witnessName: String,
            args: RuntimeValue,
            privateState: RuntimeValue,
        ): WitnessInvocation {
            assertEquals(expectedName, witnessName)
            val current = privateState.asLong()
            return WitnessInvocation(
                observed = RuntimeValue.Int(current.toString()),
                nextPrivateState = RuntimeValue.Int((current + 1L).toString()),
            )
        }
    }

    private class RegistryHandle(contract: Contract) : ContractHandle(contract) {
        suspend fun incrementBy(delta: Long): Long =
            (contract.call("incrementBy", delta) as BigInteger).toLong()
    }

    // =========================================================================
    // 1. Live ZKIR v3.2 verification (single & cross-contract call trees)
    // =========================================================================

    @Test
    fun liveZkirV32VerificationCapturesReportsForDirectAndCrossContractCalls() = runBlocking {
        simulator().use { chain ->
            assertFalse(chain.zkirCheckEnabled())
            chain.setZkirCheck(true)
            assertTrue(chain.zkirCheckEnabled())

            val adder = chain.deploy(fixtureArtifact("adder"), account = "alice")
            val caller = chain.deploy(
                fixtureArtifact("adder_caller"),
                account = "alice",
                args = contractRef(adder.address),
            )

            val directReceipt = adder.tx("add", 5)
            val directReports = directReceipt.zkirReports()
            assertEquals(1, directReports.size)
            assertEquals("add", directReports[0].circuit)
            assertTrue(directReports[0].instructionCount > 0uL, "expected positive instructionCount")
            assertTrue(directReports[0].halo2K > 0u, "expected positive halo2K")

            val crossReceipt = caller.tx("add", 7)
            val crossReports = crossReceipt.zkirReports()
            assertEquals(1, crossReceipt.calls().size)
            assertEquals(2, crossReports.size, "expected ZKIR reports for both caller and callee")
            assertTrue(crossReports.all { it.circuit == "add" })
            assertTrue(crossReports.all { it.instructionCount > 0uL })
            assertTrue(crossReports.all { it.halo2K > 0u })

            val summary = chain.profilerSummary()
            assertEquals(2, summary.size)
            assertTrue(summary.all { it.zkirInstructions != null && it.halo2K != null })

            chain.setZkirCheck(false)
            assertFalse(chain.zkirCheckEnabled())
            val unchecked = adder.tx("add", 1)
            assertTrue(unchecked.zkirReports().isEmpty())
        }
    }

    // =========================================================================
    // 2. Scoped withWitness, setWitnessSequence, witnessCalls log & revert
    // =========================================================================

    @Test
    fun scopedWitnessOverridesSequencesLogsAndSnapshotsWorkOnContractAndHandle() = runBlocking {
        simulator().use { chain ->
            val rawRegistry = chain.deploy(
                fixtureArtifact("registry"),
                account = "alice",
                privateState = 10,
                witnesses = incrementingWitness("localCount"),
            )
            val registry = RegistryHandle(rawRegistry)

            // Fallback witness executes and records in witnessCalls().
            assertEquals(10L, registry.incrementBy(2))
            assertEquals(BigInteger.valueOf(11), registry.privateState())
            val initialCalls = registry.witnessCalls()
            assertEquals(1, initialCalls.size)
            assertEquals("localCount", initialCalls[0].name)
            assertEquals(10L, initialCalls[0].observed.asLong())
            assertEquals(11L, initialCalls[0].nextPrivateState.asLong())

            // Scoped vararg Pair withWitness overrides inside block and reverts afterwards.
            val insidePair = registry.withWitness("localCount" to 777) {
                val observed = registry.incrementBy(1)
                assertEquals(2, registry.witnessCalls().size)
                assertEquals(777L, registry.witnessCalls().last().observed.asLong())
                observed
            }
            assertEquals(777L, insidePair)
            assertEquals(BigInteger.valueOf(11), registry.privateState())
            assertEquals(1, registry.witnessCalls().size, "withWitness must restore witness call log")

            // Scoped Map withWitness reverts even when the block throws.
            assertFailsWith<IllegalStateException> {
                registry.withWitness(mapOf("localCount" to 555)) {
                    assertEquals(555L, registry.incrementBy(1))
                    throw IllegalStateException("boom")
                }
            }
            assertEquals(1, registry.witnessCalls().size)

            // setWitnessWithState explicitly rotates private state.
            registry.setWitnessWithState("localCount", 888, 50)
            assertEquals(888L, registry.incrementBy(1))
            assertEquals(BigInteger.valueOf(50), registry.privateState())

            // setWitnessSequence + snapshotWitnesses/revertWitnesses rewinds sequence cursor & log.
            registry.setWitnessSequence("localCount", 100, 200)
            assertEquals(100L, registry.incrementBy(1))
            val snap = registry.snapshotWitnesses()
            val logLenAtSnap = registry.witnessCalls().size
            assertEquals(200L, registry.incrementBy(1))

            registry.revertWitnesses(snap)
            assertEquals(logLenAtSnap, registry.witnessCalls().size)
            assertEquals(200L, registry.incrementBy(1))

            // removeWitness restores fallback witness (reading rotated privateState 50).
            registry.removeWitness("localCount")
            assertEquals(50L, registry.incrementBy(1))
            assertEquals(BigInteger.valueOf(51), registry.privateState())

            registry.clearWitnesses()
            registry.clearWitnessLog()
            assertTrue(registry.witnessCalls().isEmpty())
        }
    }

    // =========================================================================
    // 3. Structured State Diffs: txWithDiff / callWithDiff, diffSince, inspectAllLedgers
    // =========================================================================

    @Test
    fun txWithDiffDiffSinceAndInspectAllLedgersReportExactStateChanges() = runBlocking {
        simulator().use { chain ->
            val adder = chain.deploy(fixtureArtifact("adder"), account = "alice")
            val caller = chain.deploy(
                fixtureArtifact("adder_caller"),
                account = "alice",
                args = contractRef(adder.address),
            )

            val baseline = chain.snapshot()

            val (receipt, diffs) = caller.txWithDiff("add", 4)
            assertEquals(diffs, receipt.stateDiffs())
            assertEquals(2, diffs.size, "both adder_caller and adder should change state")

            val directDiffResult = adder.callWithDiff("add", 3)
            assertEquals(1, directDiffResult.diffs.size)
            assertEquals("adder", directDiffResult.diffs[0].contractName)

            val adderDiff = diffs.firstOrNull { it.contractName == "adder" }
            assertNotNull(adderDiff, "expected diff entry for adder")
            assertFalse(adderDiff.isEmpty)
            val totalChange = adderDiff.changes.firstOrNull { it.field == "total" }
            assertNotNull(totalChange)
            assertEquals("modified", totalChange.kind)
            assertTrue(adderDiff.pretty.contains("adder ("), "unexpected pretty: ${adderDiff.pretty}")
            assertTrue(adderDiff.pretty.contains("~ total:"), "unexpected pretty: ${adderDiff.pretty}")

            val counter = chain.deploy(fixtureArtifact("counter"), account = "alice")
            counter.call("increment")

            val sinceBaseline = chain.diffSince(baseline)
            val counterDiff = sinceBaseline.firstOrNull { it.contractName == "counter" }
            assertNotNull(counterDiff, "expected counter diff in diffSince(baseline)")
            val roundChange = counterDiff.changes.firstOrNull { it.field == "round" }
            assertNotNull(roundChange)
            assertEquals("added", roundChange.kind)
            assertEquals("1", roundChange.after)
            assertTrue(counterDiff.pretty.contains("+ round: 1"), "unexpected pretty: ${counterDiff.pretty}")

            val allLedgers = chain.inspectAllLedgers()
            assertEquals(3, allLedgers.size)
            assertTrue(
                allLedgers.any { it.contractName == "counter" && it.fields["round"] == "1" },
                "expected counter.round == 1 in inspectAllLedgers: $allLedgers",
            )
        }
    }

    // =========================================================================
    // 4. Static Privacy Audit (MP001-MP005): clean vs leaky (MP001)
    // =========================================================================

    @Test
    fun staticPrivacyAuditPassesCleanContractAndFlagsLeakyMp001() = runBlocking {
        val cleanArt = shieldedVaultArtifact()
        val cleanReport = cleanArt.audit()
        assertEquals("shielded_vault", cleanReport.contractName)
        assertTrue(cleanReport.clean, "expected shielded_vault to be clean: ${cleanReport.pretty}")
        assertTrue(cleanReport.findings.isEmpty())
        assertEquals(cleanReport, cleanArt.assertPrivacyClean())

        val leakyArt = fixtureArtifact("registry")
        val leakyReport = leakyArt.staticAudit()
        assertFalse(leakyReport.clean, "registry returns localCount() directly and must fail MP001")
        assertTrue(
            leakyReport.findings.any { it.ruleId == "MP001" },
            "expected MP001 finding in registry audit: ${leakyReport.findings}",
        )
        val artError = assertFailsWith<Exception> { leakyArt.assertPrivacyClean() }
        assertTrue(artError.toString().contains("MP001"), "unexpected error: $artError")

        // Also verify Contract & ContractHandle audit methods on deployed instances.
        simulator().use { chain ->
            val ownerId = CompactCrypto.persistentHash(listOf(ByteArray(32) { 0x42 }))
            val cleanContract = chain.deploy(cleanArt, account = "alice", args = ownerId)
            val deployedCleanReport = cleanContract.assertPrivacyClean()
            assertTrue(deployedCleanReport.clean)
            assertTrue(deployedCleanReport.findings.isEmpty())

            val leakyContract = chain.deploy(
                leakyArt,
                account = "alice",
                privateState = 0,
                witnesses = incrementingWitness("localCount"),
            )
            val leakyHandle = RegistryHandle(leakyContract)
            val deployedLeakyReport = leakyHandle.audit()
            assertFalse(deployedLeakyReport.clean)
            assertTrue(deployedLeakyReport.findings.any { it.ruleId == "MP001" })

            val contractError = assertFailsWith<Exception> { leakyHandle.assertPrivacyClean() }
            assertTrue(contractError.toString().contains("MP001"), "unexpected error: $contractError")
        }
    }

    // =========================================================================
    // 5. 5D Profiler + Cheatcodes (warp, deal, prank/withPrank, withSnapshot)
    // =========================================================================

    @Test
    fun profilerTableJsonSummaryAndCheatcodesWorkEndToEnd() = runBlocking {
        simulator().use { chain ->
            val alice = chain.account("alice")
            val bob = chain.account("bob")

            // warp unlocks timelock at an exact Unix timestamp.
            val unlockAt = chain.now() + 3_600uL
            val lock = chain.deploy(
                fixtureArtifact("timelock"),
                account = "alice",
                args = unlockAt,
                privateState = 0,
                witnesses = incrementingWitness("nextNonce"),
            )
            assertFailsWith<Exception> { lock.call("open") }
            chain.warp(unlockAt + 1uL)
            assertEquals(unlockAt + 1uL, chain.now())
            lock.call("open")

            // deal sets exact balances (replacing prior balance) + prank / withPrank.
            val depositContract = chain.deploy(fixtureArtifact("token_deposit"), account = "alice")
            chain.deal(bob, 500L)
            assertEquals(BigInteger.valueOf(500), chain.balance(bob))
            chain.deal(bob, 300L)
            assertEquals(BigInteger.valueOf(300), chain.balance(bob))
            assertEquals(BigInteger.ZERO, chain.balance(alice))

            // Without prank, alice has 0 NIGHT -> fails.
            assertFailsWith<Exception> {
                depositContract.call("deposit", dummyShieldedCoin(10), 100)
            }

            // One-shot prank(bob) applies to the next call only.
            chain.prank(bob)
            depositContract.call("deposit", dummyShieldedCoin(10), 100)
            assertEquals(BigInteger.valueOf(200), chain.balance(bob))
            assertFailsWith<Exception> {
                depositContract.call("deposit", dummyShieldedCoin(10), 100)
            }

            // Scoped withPrank(bob) applies across calls and always stops prank afterwards.
            chain.withPrank(bob) {
                depositContract.call("deposit", dummyShieldedCoin(10), 100)
                depositContract.call("deposit", dummyShieldedCoin(10), 100)
            }
            assertEquals(BigInteger.ZERO, chain.balance(bob))

            // After withPrank finishes, alice cannot spend bob's newly dealt NIGHT.
            chain.deal(bob, 100L)
            assertFailsWith<Exception> {
                depositContract.call("deposit", dummyShieldedCoin(10), 100)
            }

            // withPrank also calls stopPrank() if the block throws.
            assertFailsWith<IllegalStateException> {
                chain.withPrank(bob) {
                    throw IllegalStateException("abort prank")
                }
            }
            assertFailsWith<Exception> {
                depositContract.call("deposit", dummyShieldedCoin(10), 100)
            }

            // withSnapshot returns block result and rolls back state afterwards (including on throw).
            val counter = chain.deploy(fixtureArtifact("counter"), account = "alice")
            val insideCount = chain.withSnapshot {
                counter.call("increment")
                counter.call("increment")
                counter.readLong("round")
            }
            assertEquals(2L, insideCount)
            assertEquals(0L, counter.readLong("round"))

            assertFailsWith<IllegalStateException> {
                chain.withSnapshot {
                    counter.call("increment")
                    assertEquals(1L, counter.readLong("round"))
                    throw IllegalStateException("abort snapshot")
                }
            }
            assertEquals(0L, counter.readLong("round"))

            // 5D profiler summary, table, JSON, and reset.
            val summary = chain.profilerSummary()
            assertTrue(summary.isNotEmpty(), "expected non-empty profilerSummary")
            assertTrue(summary.all { it.calls > 0uL })
            assertTrue(summary.all { it.avgComputeTime.isNotEmpty() && it.avgBytesWritten.isNotEmpty() })

            val table = chain.profilerTable()
            assertTrue(table.contains("Contract"), "expected table header: $table")
            assertTrue(table.contains("timelock"), "expected timelock row: $table")
            assertTrue(table.contains("counter"), "expected counter row: $table")

            val json = chain.profilerJson()
            assertTrue(json.contains("\"total_calls\""), "expected total_calls in JSON: $json")
            assertTrue(json.contains("\"total_failures\""), "expected total_failures in JSON: $json")

            chain.resetProfiler()
            assertTrue(chain.profilerSummary().isEmpty())
        }
    }

    // =========================================================================
    // 6. Stateful Kotlin DSL: chain.invariants { action(...) {}; invariant(...) {} }
    // =========================================================================

    @Test
    fun invariantDslPassesValidCampaignAndShrinksFailingCounterexampleWithStateDiffs() = runBlocking {
        val vaultArt = shieldedVaultArtifact()
        val ownerSk = ByteArray(32) { 0x42 }
        val forgedSk = ByteArray(32) { 0x99.toByte() }
        val ownerId = CompactCrypto.persistentHash(listOf(ownerSk))

        // Part A: Passing campaign using ULong/UInt overload.
        simulator().use { chain ->
            val vault = chain.deploy(vaultArt, account = "alice", args = ownerId)
            vault.setWitness("wit_guard_sk", ownerSk)

            val passReport = chain.invariants(runs = 8u, depth = 8u, seed = 0xCAFE_0001uL) {
                action("deposit", weight = 3u) { seed ->
                    val amount = (seed % 10uL) + 1uL
                    vault.call("deposit", amount)
                    "amount=$amount"
                }
                action("forged_deposit", weight = 2u) { seed ->
                    val amount = (seed % 5uL) + 1uL
                    vault.withWitness("wit_guard_sk" to forgedSk) {
                        vault.call("deposit", amount)
                    }
                    "forged=$amount"
                }
                invariant("total_bounded") {
                    val total = vault.readLong("total")
                    check(total in 0L..500L) { "unexpected total $total" }
                }
            }

            assertTrue(passReport.passed, passReport.pretty)
            assertEquals(8u, passReport.runsExecuted)
            assertTrue(passReport.revertsIgnored > 0u, "expected forged_deposit reverts to be counted")
            assertEquals(null, passReport.failure)
            assertEquals(0L, vault.readLong("total"), "chain must be restored after passing campaign")
        }

        // Part B: Failing campaign using Int/Long overload with delta-debugging shrinking & stateDiffs.
        simulator().use { chain ->
            val vault = chain.deploy(vaultArt, account = "alice", args = ownerId)
            vault.setWitness("wit_guard_sk", ownerSk)

            val failReport = chain.invariants(runs = 20, depth = 12, seed = 0xDEAD_BEEFL, maxShrinkSteps = 64) {
                action("small_deposit", weight = 3) { seed ->
                    val amount = (seed % 5uL) + 1uL
                    vault.call("deposit", amount)
                    "amount=$amount"
                }
                action("large_deposit", weight = 2) { seed ->
                    val amount = 15uL + (seed % 11uL)
                    vault.call("deposit", amount)
                    "amount=$amount"
                }
                action("forged_deposit", weight = 2) { seed ->
                    val amount = (seed % 10uL) + 1uL
                    vault.withWitness("wit_guard_sk" to forgedSk) {
                        vault.call("deposit", amount)
                    }
                    "forged=$amount"
                }
                invariant("total_below_40") {
                    val total = vault.readLong("total")
                    check(total < 40L) { "vault total reached $total >= 40" }
                }
            }

            assertFalse(failReport.passed, "total_below_40 must fail")
            val failure = assertNotNull(failReport.failure, "expected failure payload")
            assertEquals("total_below_40", failure.invariantName)
            assertTrue(failure.minimalSequence.isNotEmpty(), "expected non-empty minimalSequence")
            assertTrue(
                failure.minimalSequence.size <= failure.originalSequence.size,
                "minimalSequence (${failure.minimalSequence.size}) must be <= originalSequence (${failure.originalSequence.size})",
            )
            assertTrue(
                failure.minimalSequence.all { !it.reverted },
                "shrunk counterexample must strip reverted steps: ${failure.minimalSequence}",
            )
            assertTrue(
                failure.stateDiffs.any { diff ->
                    diff.contractName == "shielded_vault" && diff.changes.any { it.field == "total" }
                },
                "failure must include ContractStateDiffRecord for shielded_vault.total: ${failure.stateDiffs}",
            )
            assertTrue(failReport.pretty.contains("FAIL: invariant `total_below_40`"), failReport.pretty)
            assertTrue(failReport.pretty.contains("shielded_vault"), failReport.pretty)
            assertEquals(0L, vault.readLong("total"), "chain must be restored to baseline after shrinking")

            // Part C: AssertionError from kotlin.test.assertTrue inside invariant is also caught cleanly.
            val assertFailReport = chain.invariants(runs = 4, depth = 4, seed = 42L) {
                action("deposit") {
                    vault.call("deposit", 25)
                }
                invariant("assert_total_below_20") {
                    assertTrue(vault.readLong("total") < 20L, "total exceeded 20")
                }
            }
            assertFalse(assertFailReport.passed)
            assertEquals("assert_total_below_20", assertFailReport.failure?.invariantName)
            assertTrue(assertFailReport.failure?.detail?.contains("total exceeded 20") == true)
            assertEquals(0L, vault.readLong("total"))
        }
    }
}
