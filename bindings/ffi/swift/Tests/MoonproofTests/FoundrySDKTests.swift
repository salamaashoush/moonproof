import Foundation
import XCTest
@testable import Moonproof

private struct ExpectedTestError: Error, LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

private final class RegistryHandle: MoonproofContractHandle {}

final class FoundrySDKTests: XCTestCase {
    // MARK: - Fixture helpers

    private static func repoRoot(filePath: StaticString = #filePath) -> URL {
        URL(fileURLWithPath: "\(filePath)")
            .deletingLastPathComponent() // MoonproofTests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // swift
            .deletingLastPathComponent() // ffi
            .deletingLastPathComponent() // bindings
            .deletingLastPathComponent() // repo root
    }

    private func loadFixture(_ name: String) throws -> Artifact {
        let dir = Self.repoRoot()
            .appendingPathComponent("crates/test-fixtures/contracts/\(name)")
        return try Moonproof.load(dir.path)
    }

    private func loadShieldedVault() throws -> Artifact {
        let mpir = Self.repoRoot()
            .appendingPathComponent("crates/zkir-compiler/tests/fixtures/pact_shielded_vault.mpir")
        let bytes = try Data(contentsOf: mpir)
        return try artifactFromBytes(name: "shielded_vault", runtimeIr: bytes, verifierKeys: [:])
    }

    private func contractRef(_ hexAddress: String) throws -> RuntimeValue {
        guard let bytes = CompactCrypto.fromHex(hexAddress) else {
            throw ExpectedTestError(message: "invalid contract address hex: \(hexAddress)")
        }
        return CompactContractAddress(bytes: bytes).toRuntimeValue()
    }

    private func dummyShieldedCoin(value: Int64) -> RuntimeValue {
        .object(entries: [
            RuntimeValueEntry(key: "nonce", value: .bytes(value: Data(repeating: 0x11, count: 32))),
            RuntimeValueEntry(key: "color", value: .bytes(value: Data(repeating: 0x22, count: 32))),
            RuntimeValueEntry(key: "value", value: .integer(value)),
        ])
    }

    // MARK: - 1. Live ZKIR v3.2 Verification

    func testLiveZkirVerificationSingleAndCrossContract() async throws {
        let chain = try simulator()
        XCTAssertFalse(chain.zkirCheckEnabled())
        try chain.setZkirCheck(enabled: true)
        XCTAssertTrue(chain.zkirCheckEnabled())

        let adder = try await chain.deploy(try loadFixture("adder"))
        let caller = try await chain.deploy(
            try loadFixture("adder_caller"),
            args: try contractRef(adder.address())
        )

        // Direct call verified with live ZKIR v3.2.
        let direct = try await adder.tx("add", 5)
        let directReports = direct.zkirReports()
        XCTAssertEqual(directReports.count, 1)
        XCTAssertEqual(directReports[0].circuit, "add")
        XCTAssertGreaterThan(directReports[0].instructionCount, 0)
        XCTAssertGreaterThan(directReports[0].halo2K, 0)

        // Cross-contract call verifies BOTH `adder_caller::add` and callee `adder::add`.
        let cross = try await caller.tx("add", 7)
        XCTAssertEqual(cross.calls().count, 1)
        let crossReports = cross.zkirReports()
        XCTAssertEqual(crossReports.count, 2)
        XCTAssertTrue(crossReports.allSatisfy { $0.circuit == "add" })
        XCTAssertTrue(crossReports.allSatisfy { $0.instructionCount > 0 })
        XCTAssertTrue(crossReports.allSatisfy { $0.halo2K > 0 })

        // Profiler captures ZKIR instruction counts and Halo2 k for both contracts.
        let summary = try await chain.profilerSummary()
        XCTAssertEqual(summary.count, 2)
        XCTAssertTrue(summary.allSatisfy { $0.zkirInstructions != nil })
        XCTAssertTrue(summary.allSatisfy { $0.halo2K != nil })

        // Disabling zkir_check leaves `zkirReports()` empty again.
        try chain.setZkirCheck(enabled: false)
        XCTAssertFalse(chain.zkirCheckEnabled())
        let unchecked = try await adder.tx("add", 1)
        XCTAssertTrue(unchecked.zkirReports().isEmpty)
    }

    // MARK: - 2. Scoped `withWitness`, `setWitnessSequence`, and `witnessCalls()` log & revert

    func testScopedWithWitnessSequenceAndLogRevert() async throws {
        let chain = try simulator()
        let fallback = WitnessMap().stateful("localCount") { _, privateState in
            guard let count = privateState.int64Value else {
                throw ExpectedTestError(message: "expected integer private state, got \(privateState)")
            }
            return WitnessInvocation(
                observed: .integer(count),
                nextPrivateState: .integer(count + 1)
            )
        }

        let registry = try await chain.deploy(
            try loadFixture("registry"),
            privateState: 10,
            witnesses: fallback
        )
        let handle = RegistryHandle(contract: registry)

        // 1. Host fallback runs and records invocation in witness log.
        let r1 = try await registry.call("incrementBy", 2)
        XCTAssertEqual(r1.int64Value, 10)
        let ps1 = try await registry.privateState().int64Value
        XCTAssertEqual(ps1, 11)
        let calls1 = try await registry.witnessCalls()
        XCTAssertEqual(calls1.count, 1)
        XCTAssertEqual(calls1[0].name, "localCount")
        XCTAssertEqual(calls1[0].observed.int64Value, 10)
        XCTAssertEqual(calls1[0].nextPrivateState.int64Value, 11)

        // 2. Scoped `withWitness` overrides witness inside closure and restores witnesses + log on exit.
        let scopedResult = try await registry.withWitness(["localCount": 777]) {
            let observed = try await registry.call("incrementBy", 2)
            let innerCalls = try await registry.witnessCalls()
            XCTAssertEqual(innerCalls.count, 2)
            return observed
        }
        XCTAssertEqual(scopedResult.int64Value, 777)
        let ps2 = try await registry.privateState().int64Value
        XCTAssertEqual(ps2, 11)
        let callsAfterScope = try await registry.witnessCalls()
        XCTAssertEqual(callsAfterScope.count, 1)

        // 3. Throwing inside `withWitness` still reverts overrides cleanly (also exercised on `MoonproofContractHandle`).
        do {
            let _: Int = try await handle.withWitness(["localCount": 999]) {
                let obs = try await registry.call("incrementBy", 1)
                XCTAssertEqual(obs.int64Value, 999)
                throw ExpectedTestError(message: "intentional abort")
            }
            XCTFail("expected error to propagate")
        } catch is ExpectedTestError {
            // Expected
        }
        let callsAfterThrow = try await handle.witnessCalls()
        XCTAssertEqual(callsAfterThrow.count, 1)

        // 4. `setWitnessWithState` rotates private state explicitly.
        try await handle.setWitnessWithState("localCount", 888, nextPrivateState: 50)
        let r3 = try await registry.call("incrementBy", 1)
        XCTAssertEqual(r3.int64Value, 888)
        let ps3 = try await registry.privateState().int64Value
        XCTAssertEqual(ps3, 50)

        // 5. `setWitnessSequence` + `snapshotWitnesses` / `revertWitnesses` rewinds cursor and call log.
        try await handle.setWitnessSequence("localCount", [100, 200])
        let r4 = try await registry.call("incrementBy", 1)
        XCTAssertEqual(r4.int64Value, 100)

        let wsnap = try await handle.snapshotWitnesses()
        let logLenAtSnap = try await handle.witnessCalls().count
        XCTAssertEqual(logLenAtSnap, 3)

        let r5 = try await registry.call("incrementBy", 1)
        XCTAssertEqual(r5.int64Value, 200)

        try await handle.revertWitnesses(wsnap)
        let callsAfterRevert = try await handle.witnessCalls().count
        XCTAssertEqual(callsAfterRevert, logLenAtSnap)

        let r5Again = try await registry.call("incrementBy", 1)
        XCTAssertEqual(r5Again.int64Value, 200)

        // 6. `removeWitness` restores host fallback using rotated private state `50`; `clearWitnesses` & `clearWitnessLog` clear state.
        try await handle.removeWitness("localCount")
        let r6 = try await registry.call("incrementBy", 1)
        XCTAssertEqual(r6.int64Value, 50)
        let ps6 = try await registry.privateState().int64Value
        XCTAssertEqual(ps6, 51)

        try await handle.clearWitnesses()
        try await handle.clearWitnessLog()
        let clearedCalls = try await handle.witnessCalls()
        XCTAssertTrue(clearedCalls.isEmpty)
    }

    // MARK: - 3. `callWithDiff` / `txWithDiff`, `diffSince`, `inspectAllLedgers`

    func testCallWithDiffTxWithDiffDiffSinceAndInspectAllLedgers() async throws {
        let chain = try simulator()
        let adder = try await chain.deploy(try loadFixture("adder"))
        let caller = try await chain.deploy(
            try loadFixture("adder_caller"),
            args: try contractRef(adder.address())
        )

        let baseline = try await chain.snapshot()

        // Cross-contract `callWithDiff` mutates both `adder_caller.last` and `adder.total`.
        let res = try await caller.callWithDiff("add", 4)
        XCTAssertEqual(res.receipt.stateDiffs(), res.diffs)
        XCTAssertEqual(res.diffs.count, 2)

        guard let adderDiff = res.diffs.first(where: { $0.contractName == "adder" }) else {
            return XCTFail("expected adder diff in \(res.diffs)")
        }
        XCTAssertFalse(adderDiff.isEmpty)
        XCTAssertEqual(adderDiff.change(for: "total")?.kind, "modified")
        XCTAssertTrue(adderDiff.pretty.contains("adder ("), "unexpected pretty: \(adderDiff.pretty)")
        XCTAssertTrue(adderDiff.pretty.contains("~ total:"), "unexpected pretty: \(adderDiff.pretty)")

        // `txWithDiff` alias on `Contract` and `MoonproofContractHandle`.
        let txDiffRes = try await adder.txWithDiff("add", 3)
        XCTAssertEqual(txDiffRes.diffs.count, 1)
        XCTAssertEqual(
            txDiffRes.diffs[0].change(for: "total")?.after,
            "0x" + CompactCrypto.toHex(CompactCrypto.fieldBytes32(7))
        )

        let handle = RegistryHandle(contract: adder)
        let handleDiffRes = try await handle.txWithDiff("add", 2)
        XCTAssertEqual(
            handleDiffRes.diffs[0].change(for: "total")?.after,
            "0x" + CompactCrypto.toHex(CompactCrypto.fieldBytes32(9))
        )

        // Deploy a fresh `counter` after `baseline` and increment it.
        let counter = try await chain.deploy(try loadFixture("counter"))
        _ = try await counter.call("increment")

        // `diffSince` reports newly added `counter.round` (`+`).
        let since = try await chain.diffSince(baseline)
        guard let counterDiff = since.first(where: { $0.contractName == "counter" }) else {
            return XCTFail("expected counter diff in \(since)")
        }
        let roundChange = counterDiff.change(for: "round")
        XCTAssertEqual(roundChange?.kind, "added")
        XCTAssertEqual(roundChange?.after, "1")
        XCTAssertTrue(counterDiff.pretty.contains("+ round: 1"), "unexpected pretty: \(counterDiff.pretty)")

        // `inspectAllLedgers` returns all 3 deployed contracts.
        let all = try await chain.inspectAllLedgers()
        XCTAssertEqual(all.count, 3)
        XCTAssertTrue(
            all.contains { $0.contractName == "counter" && $0.fields["round"] == "1" },
            "expected counter snapshot with round=1 in \(all)"
        )
    }

    // MARK: - 4. Static Privacy Audit (`MP001`–`MP005`): clean vs leaky (`MP001`)

    func testStaticPrivacyAuditCleanVsLeakyMP001() async throws {
        // Clean artifact: `shielded_vault`.
        let cleanArtifact = try loadShieldedVault()
        let cleanReport = cleanArtifact.audit()
        XCTAssertEqual(cleanReport.contractName, "shielded_vault")
        XCTAssertTrue(cleanReport.isClean)
        XCTAssertTrue(cleanReport.findings.isEmpty)

        let checkedClean = try cleanArtifact.assertPrivacyClean()
        XCTAssertTrue(checkedClean.isClean)

        // Leaky artifact: `registry` directly discloses `localCount()` witness -> MP001.
        let leakyArtifact = try loadFixture("registry")
        let leakyReport = leakyArtifact.audit()
        XCTAssertFalse(leakyReport.isClean)
        XCTAssertTrue(leakyReport.hasRule("MP001"), "expected MP001 in findings: \(leakyReport.findings)")

        do {
            _ = try leakyArtifact.assertPrivacyClean()
            XCTFail("expected assertPrivacyClean() to fail on leaky registry artifact")
        } catch {
            XCTAssertTrue(String(describing: error).contains("MP001"), "unexpected error: \(error)")
        }

        // Deployed contracts via `Contract.audit()` / `Contract.assertPrivacyClean()` & `MoonproofContractHandle`.
        let chain = try simulator()
        let ownerId = CompactCrypto.persistentHash([Data(repeating: 0x42, count: 32)])
        let cleanContract = try await chain.deploy(cleanArtifact, args: .bytes(value: ownerId))
        let leakyContract = try await chain.deploy(leakyArtifact, privateState: 0)
        let leakyHandle = RegistryHandle(contract: leakyContract)

        let deployedClean = try await cleanContract.assertPrivacyClean()
        XCTAssertTrue(deployedClean.isClean)

        let deployedLeakyReport = try await leakyHandle.audit()
        XCTAssertTrue(deployedLeakyReport.hasRule("MP001"))

        do {
            _ = try await leakyHandle.assertPrivacyClean()
            XCTFail("expected assertPrivacyClean() to fail on deployed leaky contract")
        } catch {
            XCTAssertTrue(String(describing: error).contains("MP001"), "unexpected error: \(error)")
        }
    }

    // MARK: - 5. 5D Profiler + Cheatcodes (`warp`, `deal`, `withPrank`, `withSnapshot`)

    func testProfilerCheatcodesWarpDealWithPrankAndWithSnapshot() async throws {
        let chain = try simulator()
        let bob = try chain.account(name: "bob")
        let aliceHolder = try chain.holderForAccount(name: "alice")
        let bobHolder = try chain.holderForAccount(name: "bob")

        // 1. `warp` unlocks a timelock contract at an exact Unix timestamp.
        let startNow = try await chain.now()
        let unlockAt = startNow + 3_600
        let nextNonce = WitnessMap().stateful("nextNonce") { _, privateState in
            let n = privateState.int64Value ?? 0
            return WitnessInvocation(observed: .integer(n), nextPrivateState: .integer(n + 1))
        }
        let timelock = try await chain.deploy(
            try loadFixture("timelock"),
            args: .uinteger(unlockAt),
            privateState: 0,
            witnesses: nextNonce
        )

        do {
            _ = try await timelock.call("open")
            XCTFail("timelock must reject open before unlockAt")
        } catch {
            // Expected
        }

        try await chain.warp(to: unlockAt + 1)
        let warpedNow = try await chain.now()
        XCTAssertEqual(warpedNow, unlockAt + 1)
        _ = try await timelock.call("open")

        // 2. `deal` sets exact balances (replacing previous balance) + scoped `withPrank`.
        let depositContract = try await chain.deploy(try loadFixture("token_deposit"))
        try await chain.deal(bobHolder, amount: 500)
        let bobBal1 = try await chain.balance(holder: bobHolder, token: nil)
        XCTAssertEqual(bobBal1, "500")
        try await chain.deal(bobHolder, amount: "300")
        let bobBal2 = try await chain.balance(holder: bobHolder, token: nil)
        XCTAssertEqual(bobBal2, "300")
        let aliceBal = try await chain.balance(holder: aliceHolder, token: nil)
        XCTAssertEqual(aliceBal, "0")

        let coin = dummyShieldedCoin(value: 10)

        // Without prank, alice has 0 NIGHT -> fails.
        do {
            _ = try await depositContract.call("deposit", coin, 100)
            XCTFail("alice has 0 NIGHT and should fail deposit")
        } catch {
            // Expected
        }

        // Scoped `withPrank(bob)` pays from bob's balance and stops prank on return.
        try await chain.withPrank(bob) {
            _ = try await depositContract.call("deposit", coin, 100)
            _ = try await depositContract.call("deposit", coin, 100)
        }
        let bobBalAfterPrank = try await chain.balance(holder: bobHolder, token: nil)
        XCTAssertEqual(bobBalAfterPrank, "100")

        // After `withPrank`, alice is back as caller -> fails.
        do {
            _ = try await depositContract.call("deposit", coin, 100)
            XCTFail("after withPrank, alice must not spend bob's NIGHT")
        } catch {
            // Expected
        }

        // Throwing inside `withPrank` still stops prank cleanly!
        do {
            try await chain.withPrank(bob) {
                throw ExpectedTestError(message: "abort inside prank")
            }
            XCTFail("expected error to propagate")
        } catch is ExpectedTestError {
            // Expected
        }

        do {
            _ = try await depositContract.call("deposit", coin, 100)
            XCTFail("after throwing withPrank, prank must have been stopped")
        } catch {
            // Expected
        }

        // 3. `withSnapshot` executes mutations and always reverts (on normal return AND on throw).
        let counter = try await chain.deploy(try loadFixture("counter"))
        let insideRound = try await chain.withSnapshot {
            _ = try await counter.call("increment")
            _ = try await counter.call("increment")
            return try await counter.readInt64("round")
        }
        XCTAssertEqual(insideRound, 2)
        let roundAfterSnap = try await counter.readInt64("round")
        XCTAssertEqual(roundAfterSnap, 0)

        do {
            try await chain.withSnapshot {
                _ = try await counter.call("increment")
                let midRound = try await counter.readInt64("round")
                XCTAssertEqual(midRound, 1)
                throw ExpectedTestError(message: "abort inside snapshot")
            }
            XCTFail("expected error to propagate")
        } catch is ExpectedTestError {
            // Expected
        }
        let roundAfterThrowSnap = try await counter.readInt64("round")
        XCTAssertEqual(roundAfterThrowSnap, 0)

        // 4. 5D Profiler (`profilerSummary`, `profilerTable`, `profilerJson`, `resetProfiler`).
        let summary = try await chain.profilerSummary()
        XCTAssertFalse(summary.isEmpty)

        let table = try await chain.profilerTable()
        XCTAssertTrue(table.contains("Contract"), "table missing header: \(table)")
        XCTAssertTrue(table.contains("timelock"), "table missing timelock: \(table)")
        XCTAssertTrue(table.contains("counter"), "table missing counter: \(table)")

        let jsonStr = try await chain.profilerJson()
        let jsonData = try XCTUnwrap(jsonStr.data(using: .utf8))
        let jsonObj = try XCTUnwrap(try JSONSerialization.jsonObject(with: jsonData) as? [String: Any])
        let totalCalls = try XCTUnwrap(jsonObj["total_calls"] as? Int)
        let totalFailures = try XCTUnwrap(jsonObj["total_failures"] as? Int)
        XCTAssertGreaterThanOrEqual(totalCalls, 5)
        XCTAssertGreaterThanOrEqual(totalFailures, 3)

        try await chain.resetProfiler()
        let resetSummary = try await chain.profilerSummary()
        XCTAssertTrue(resetSummary.isEmpty)
    }

    // MARK: - 6. Stateful Invariant Fuzzing (`@resultBuilder` + Fluent `InvariantSuite`)

    func testStatefulInvariantFuzzingPassingAndShrinkingCounterexample() async throws {
        let vaultArt = try loadShieldedVault()
        let ownerSk = Data(repeating: 0x42, count: 32)
        let forgedSk = Data(repeating: 0x99, count: 32)
        let ownerId = CompactCrypto.persistentHash([ownerSk])

        // --- Part A: Passing campaign via `@resultBuilder` `chain.invariants(...)` ---
        let chain = try simulator()
        let vault = try await chain.deploy(vaultArt, args: .bytes(value: ownerId))
        try await vault.setWitness("wit_guard_sk", .bytes(value: ownerSk))

        let passReport = try await chain.invariants(runs: 8, depth: 8, seed: 0xCAFE_0001) {
            Action("deposit", weight: 3) { seed in
                let amount = Int64(seed % 10) + 1
                _ = try await vault.call("deposit", .integer(amount))
                return "amount=\(amount)"
            }
            Action("forged_deposit", weight: 2) { seed in
                let amount = Int64(seed % 5) + 1
                try await vault.withWitness("wit_guard_sk", .bytes(value: forgedSk)) {
                    _ = try await vault.call("deposit", .integer(amount))
                }
            }
            Invariant("total_non_negative_and_bounded") {
                let total = try await vault.readInt64("total")
                try invariantAssert(total >= 0 && total <= 500, "unexpected total \(total)")
            }
        }

        XCTAssertTrue(passReport.isOk, passReport.pretty)
        XCTAssertEqual(passReport.runsExecuted, 8)
        XCTAssertGreaterThan(passReport.revertsIgnored, 0)
        XCTAssertNil(passReport.failure)
        let totalAfterPass = try await vault.readInt64("total")
        XCTAssertEqual(totalAfterPass, 0, "chain must be restored after passing campaign")

        // --- Part B: Failing campaign via `@resultBuilder` with delta-debugging shrinking + stateDiffs ---
        let failReport = try await chain.invariants(
            runs: 20,
            depth: 12,
            seed: 0xDEAD_BEEF,
            maxShrinkSteps: 64
        ) {
            Action("small_deposit", weight: 3) { seed in
                let amount = Int64(seed % 5) + 1
                _ = try await vault.call("deposit", .integer(amount))
                return "amount=\(amount)"
            }
            Action("large_deposit", weight: 2) { seed in
                let amount = Int64(15 + (seed % 11))
                _ = try await vault.call("deposit", .integer(amount))
                return "amount=\(amount)"
            }
            Action("forged_deposit", weight: 2) { seed in
                let amount = Int64(seed % 10) + 1
                try await vault.withWitness("wit_guard_sk", .bytes(value: forgedSk)) {
                    _ = try await vault.call("deposit", .integer(amount))
                }
            }
            Invariant("total_below_40") {
                let total = try await vault.readInt64("total")
                guard total < 40 else {
                    throw InvariantViolation("vault total reached \(total) >= 40")
                }
            }
        }

        XCTAssertFalse(failReport.isOk, "total_below_40 must fail")
        let failure = try XCTUnwrap(failReport.failure)
        XCTAssertEqual(failure.invariantName, "total_below_40")
        XCTAssertFalse(failure.minimalSequence.isEmpty)
        XCTAssertLessThanOrEqual(failure.minimalSequence.count, failure.originalSequence.count)
        XCTAssertTrue(
            failure.minimalSequence.allSatisfy { !$0.reverted },
            "shrunk sequence must strip reverted steps: \(failure.minimalSequence)"
        )
        XCTAssertTrue(
            failure.stateDiffs.contains { diff in
                diff.contractName == "shielded_vault" && diff.change(for: "total") != nil
            },
            "failure must include ContractStateDiffRecord for shielded_vault.total: \(failure.stateDiffs)"
        )
        XCTAssertTrue(failReport.pretty.contains("FAIL: invariant `total_below_40`"), failReport.pretty)
        XCTAssertTrue(failReport.pretty.contains("shielded_vault"), failReport.pretty)
        let totalAfterFail = try await vault.readInt64("total")
        XCTAssertEqual(totalAfterFail, 0, "chain must be restored after shrinking")

        // --- Part C: Fluent programmatic `InvariantSuite` composition ---
        let fluentReport = try await chain.invariants()
            .action("deposit", weight: 2) { seed in
                let amount = Int64(seed % 4) + 1
                _ = try await vault.call("deposit", .integer(amount))
                return "amount=\(amount)"
            }
            .invariant("total_non_negative") {
                let total = try await vault.readInt64("total")
                try invariantAssert(total >= 0, "negative total \(total)")
            }
            .run(runs: 6, depth: 6, seed: 7)

        XCTAssertTrue(fluentReport.isOk, fluentReport.pretty)
        XCTAssertEqual(fluentReport.runsExecuted, 6)
        let totalAfterFluent = try await vault.readInt64("total")
        XCTAssertEqual(totalAfterFluent, 0)

        // Standalone unbound `InvariantSuite` run via `run(on: chain, ...)`.
        let standalone = InvariantSuite()
            .action("deposit") { _ in
                _ = try await vault.call("deposit", 1)
            }
            .invariant("bounded") {
                let total = try await vault.readInt64("total")
                try invariantAssert(total <= 100, "exceeded 100")
            }
        let standaloneReport = try await standalone.run(on: chain, runs: 4, depth: 4, seed: 11)
        XCTAssertTrue(standaloneReport.isOk, standaloneReport.pretty)
        let totalAfterStandalone = try await vault.readInt64("total")
        XCTAssertEqual(totalAfterStandalone, 0)
    }
}
