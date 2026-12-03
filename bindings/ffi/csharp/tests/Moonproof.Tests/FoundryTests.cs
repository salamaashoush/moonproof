using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading.Tasks;
using Moonproof;
using uniffi.moonproof;
using Xunit;

namespace Moonproof.Tests;

public sealed class FoundryTests {
    private static string RepoRoot {
        get {
            var dir = new DirectoryInfo(AppContext.BaseDirectory);
            while (dir is not null) {
                if (File.Exists(Path.Combine(dir.FullName, "Cargo.toml"))
                    && Directory.Exists(Path.Combine(dir.FullName, "crates", "test-fixtures"))) {
                    return dir.FullName;
                }
                dir = dir.Parent;
            }
            throw new DirectoryNotFoundException(
                $"Could not locate moonproof repo root starting from '{AppContext.BaseDirectory}'."
            );
        }
    }

    private static Artifact LoadContractFixture(string name) {
        var path = Path.Combine(RepoRoot, "crates", "test-fixtures", "contracts", name);
        return MoonproofSdk.Load(path);
    }

    private static Artifact LoadShieldedVaultArtifact() {
        var path = Path.Combine(
            RepoRoot,
            "crates",
            "zkir-compiler",
            "tests",
            "fixtures",
            "pact_shielded_vault.mpir"
        );
        return MoonproofSdk.ArtifactFromBytes("shielded_vault", File.ReadAllBytes(path));
    }

    private static RuntimeValue ContractRef(string hexAddress) =>
        RuntimeValues.Object(("bytes", RuntimeValues.Bytes(Convert.FromHexString(hexAddress))));

    private static RuntimeValue DummyShieldedCoin(ulong value) =>
        RuntimeValues.Object(
            ("nonce", RuntimeValues.Bytes(Enumerable.Repeat((byte)0x11, 32).ToArray())),
            ("color", RuntimeValues.Bytes(Enumerable.Repeat((byte)0x22, 32).ToArray())),
            ("value", RuntimeValues.Int(value))
        );

    private sealed class TypedVaultHandle : ContractHandleBase {
        public TypedVaultHandle(Contract contract) : base(contract) { }
    }

    // =========================================================================
    // 1. Live ZKIR v3.2 verification (direct + cross-contract)
    // =========================================================================

    [Fact]
    public async Task LiveZkirCheck_VerifiesSingleAndCrossContractCalls() {
        using var chain = MoonproofSdk.Simulator();
        Assert.False(chain.ZkirCheckEnabled());

        chain.SetZkirCheck(true);
        Assert.True(chain.ZkirCheckEnabled());

        using var adderArt = LoadContractFixture("adder");
        using var callerArt = LoadContractFixture("adder_caller");

        using var adder = await chain.DeployArtifact(adderArt);
        using var caller = await chain.DeployArtifactWith(
            callerArt,
            new DeployOptions(null, ContractRef(adder.Address()), null),
            null
        );

        // Direct call verified with live ZKIR v3.2
        using var direct = await adder.TxAsync("add", RuntimeValues.Int(5));
        var directReports = direct.ZkirReports();
        Assert.Single(directReports);
        Assert.Equal("add", directReports[0].Circuit);
        Assert.True(directReports[0].InstructionCount > 0);
        Assert.True(directReports[0].Halo2K > 0);

        // Cross-contract call verifies both caller and callee frames
        using var cross = await caller.TxAsync("add", RuntimeValues.Int(7));
        Assert.Single(cross.Calls());
        var crossReports = cross.ZkirReports();
        Assert.Equal(2, crossReports.Length);
        Assert.All(crossReports, r => {
            Assert.Equal("add", r.Circuit);
            Assert.True(r.InstructionCount > 0);
            Assert.True(r.Halo2K > 0);
        });

        // Profiler captures ZKIR instruction counts and Halo2 k
        var summary = await chain.ProfilerSummaryAsync();
        Assert.Equal(2, summary.Length);
        Assert.All(summary, row => {
            Assert.NotNull(row.ZkirInstructions);
            Assert.True(row.ZkirInstructions!.Value > 0);
            Assert.NotNull(row.Halo2K);
            Assert.True(row.Halo2K!.Value > 0);
        });

        // Disabling ZKIR check leaves ZkirReports empty again
        chain.SetZkirCheck(false);
        Assert.False(chain.ZkirCheckEnabled());
        using var uncheckedReceipt = await adder.TxAsync("add", RuntimeValues.Int(1));
        Assert.Empty(uncheckedReceipt.ZkirReports());
    }

    // =========================================================================
    // 2. ScopedWitnessAsync + SetWitnessSequenceAsync + WitnessCallsAsync + revert
    // =========================================================================

    [Fact]
    public async Task LayeredWitnesses_ScopedOverridesSequencesAndCallLogs() {
        using var chain = MoonproofSdk.Simulator();
        using var registryArt = LoadContractFixture("registry");

        var fallback = new WitnessMap().WithPrivateState("localCount", (_, ps) => {
            var count = ps.AsInt64();
            return new WitnessInvocation(RuntimeValues.Int(count), RuntimeValues.Int(count + 1));
        });

        using var registry = await chain.DeployArtifactWith(
            registryArt,
            new DeployOptions(null, null, RuntimeValues.Int(10)),
            fallback
        );

        // 1. Fallback host WitnessMap runs and is recorded in WitnessCallsAsync()
        var r1 = await registry.CallAsync("incrementBy", RuntimeValues.Int(2));
        Assert.Equal(10, r1.AsInt64());
        Assert.Equal(11, (await registry.PrivateState()).AsInt64());

        var initialLog = await registry.WitnessCallsAsync();
        Assert.Single(initialLog);
        Assert.Equal("localCount", initialLog[0].Name);
        Assert.Equal(10, initialLog[0].Observed.AsInt64());
        Assert.Equal(11, initialLog[0].NextPrivateState.AsInt64());

        // 2. Single-key `await using (await contract.ScopedWitnessAsync(...))` reverts overrides & log
        await using (await registry.ScopedWitnessAsync("localCount", 777UL)) {
            var rScoped = await registry.CallAsync("incrementBy", RuntimeValues.Int(1));
            Assert.Equal(777, rScoped.AsInt64());
            Assert.Equal(11, (await registry.PrivateState()).AsInt64());
            Assert.Equal(2, (await registry.WitnessCallsAsync()).Length);
        }
        // Reverted back to pre-scope witness snapshot (log len == 1, no override)
        Assert.Single(await registry.WitnessCallsAsync());

        // 3. Dictionary `ScopedWitnessAsync` + closure `WithWitnessAsync`
        await using (await registry.ScopedWitnessAsync(new Dictionary<string, object?> { ["localCount"] = 555UL })) {
            var rDict = await registry.CallAsync("incrementBy", RuntimeValues.Int(1));
            Assert.Equal(555, rDict.AsInt64());
        }
        var closureResult = await registry.WithWitnessAsync(
            "localCount",
            333UL,
            async () => (await registry.CallAsync("incrementBy", RuntimeValues.Int(1))).AsInt64()
        );
        Assert.Equal(333, closureResult);
        Assert.Single(await registry.WitnessCallsAsync());

        // 4. `SetWitnessWithStateAsync` rotates private state explicitly
        await registry.SetWitnessWithStateAsync("localCount", 888UL, 50UL);
        var rRotated = await registry.CallAsync("incrementBy", RuntimeValues.Int(1));
        Assert.Equal(888, rRotated.AsInt64());
        Assert.Equal(50, (await registry.PrivateState()).AsInt64());

        // 5. `SetWitnessSequenceAsync` + `SnapshotWitnessesAsync` / `RevertWitnessesAsync` rewinds cursor
        await registry.SetWitnessSequenceAsync("localCount", 100UL, 200UL);
        Assert.Equal(100, (await registry.CallAsync("incrementBy", RuntimeValues.Int(1))).AsInt64());

        var wsnap = await registry.SnapshotWitnessesAsync();
        var logLenAtSnap = (await registry.WitnessCallsAsync()).Length;

        Assert.Equal(200, (await registry.CallAsync("incrementBy", RuntimeValues.Int(1))).AsInt64());
        await registry.RevertWitnessesAsync(wsnap);
        Assert.Equal(logLenAtSnap, (await registry.WitnessCallsAsync()).Length);

        // Cursor rewound to 200!
        Assert.Equal(200, (await registry.CallAsync("incrementBy", RuntimeValues.Int(1))).AsInt64());

        // 6. `RemoveWitnessAsync` restores fallback to host WitnessMap (using rotated state 50 -> 51)
        await registry.RemoveWitnessAsync("localCount");
        Assert.Equal(50, (await registry.CallAsync("incrementBy", RuntimeValues.Int(1))).AsInt64());
        Assert.Equal(51, (await registry.PrivateState()).AsInt64());

        // 7. `ClearWitnessesAsync` + `ClearWitnessLogAsync`
        await registry.ClearWitnessesAsync();
        await registry.ClearWitnessLogAsync();
        Assert.Empty(await registry.WitnessCallsAsync());

        // 8. Dictionary `ScopedWitnessAsync` with bytes (`wit_guard_sk`) on shielded_vault
        using var vaultArt = LoadShieldedVaultArtifact();
        var ownerSk = Enumerable.Repeat((byte)0x42, 32).ToArray();
        var wrongSk = Enumerable.Repeat((byte)0x99, 32).ToArray();
        var ownerId = CompactCrypto.PersistentHash(new[] { ownerSk });

        using var vault = await chain.DeployArtifactWith(
            vaultArt,
            new DeployOptions(null, RuntimeValues.Bytes(ownerId), null),
            null
        );
        await vault.SetWitnessAsync("wit_guard_sk", ownerSk);
        await vault.CallAsync("deposit", RuntimeValues.Int(5));
        Assert.Equal(5, await vault.ReadInt64Async("total"));

        await using (await vault.ScopedWitnessAsync(new Dictionary<string, object?> { ["wit_guard_sk"] = wrongSk })) {
            await Assert.ThrowsAsync<TestkitException.Reverted>(
                () => vault.CallAsync("deposit", RuntimeValues.Int(5))
            );
        }
        // Owner witness restored automatically after `await using`!
        await vault.CallAsync("deposit", RuntimeValues.Int(7));
        Assert.Equal(12, await vault.ReadInt64Async("total"));
    }

    // =========================================================================
    // 3. TxWithDiffAsync / CallWithDiffAsync + DiffSinceAsync + InspectAllLedgersAsync
    // =========================================================================

    [Fact]
    public async Task StateDiffs_TxWithDiffDiffSinceAndInspectAllLedgers() {
        using var chain = MoonproofSdk.Simulator();
        using var adderArt = LoadContractFixture("adder");
        using var callerArt = LoadContractFixture("adder_caller");
        using var counterArt = LoadContractFixture("counter");

        using var adder = await chain.DeployArtifact(adderArt);
        using var caller = await chain.DeployArtifactWith(
            callerArt,
            new DeployOptions(null, ContractRef(adder.Address()), null),
            null
        );

        var baseline = await chain.Snapshot();

        // Cross-contract call mutates both `adder_caller.last` and `adder.total`
        using var outcome = await caller.TxWithDiffAsync("add", RuntimeValues.Int(4));
        Assert.Equal(2, outcome.Diffs.Length);
        Assert.Equal(2, outcome.Receipt.StateDiffs().Length);

        var adderDiff = Assert.Single(outcome.Diffs, d => d.ContractName == "adder");
        Assert.False(adderDiff.IsEmpty);
        var totalChange = Assert.Single(adderDiff.Changes, c => c.Field == "total");
        Assert.Equal("modified", totalChange.Kind);
        Assert.Contains("adder (", adderDiff.Pretty);
        Assert.Contains("~ total:", adderDiff.Pretty);

        // `CallWithDiffAsync` alias works identically
        using var outcome2 = await adder.CallWithDiffAsync("add", RuntimeValues.Int(6));
        Assert.Single(outcome2.Diffs);
        Assert.Equal("adder", outcome2.Diffs[0].ContractName);

        // Deploy a fresh `counter` after `baseline` and increment it
        using var counter = await chain.DeployArtifact(counterArt);
        using var _ = await counter.TxAsync("increment");

        // `DiffSinceAsync(baseline)` captures both modified contracts and newly added counter field
        var since = await chain.DiffSinceAsync(baseline);
        var counterDiff = Assert.Single(since, d => d.ContractName == "counter");
        var roundChange = Assert.Single(counterDiff.Changes, c => c.Field == "round");
        Assert.Equal("added", roundChange.Kind);
        Assert.Equal("1", roundChange.After);
        Assert.Contains("+ round: 1", counterDiff.Pretty);

        // `InspectAllLedgersAsync()` returns all 3 deployed contracts
        var allLedgers = await chain.InspectAllLedgersAsync();
        Assert.Equal(3, allLedgers.Length);
        var counterLedger = Assert.Single(allLedgers, l => l.ContractName == "counter");
        Assert.Equal("1", counterLedger.Fields["round"]);
    }

    // =========================================================================
    // 4. Static privacy audit (`AuditAsync` / `AssertPrivacyCleanAsync`) clean vs leaky (`MP001`)
    // =========================================================================

    [Fact]
    public async Task StaticPrivacyAudit_PassesCleanAndCatchesLeakyMP001() {
        using var cleanArt = LoadShieldedVaultArtifact();
        var cleanArtReport = cleanArt.StaticAudit();
        Assert.Equal("shielded_vault", cleanArtReport.ContractName);
        Assert.True(cleanArtReport.Clean);
        Assert.Empty(cleanArtReport.Findings);
        Assert.True(cleanArtReport.CircuitsAnalyzed > 0);

        var assertedClean = cleanArt.AssertPrivacyClean();
        Assert.True(assertedClean.Clean);

        // `registry` directly returns `disclose(localCount())` -> triggers MP001
        using var leakyArt = LoadContractFixture("registry");
        var leakyArtReport = leakyArt.Audit();
        Assert.False(leakyArtReport.Clean);
        Assert.Contains(leakyArtReport.Findings, f => f.RuleId == "MP001");

        var artErr = Assert.Throws<TestkitException.Verify>(() => leakyArt.AssertPrivacyClean());
        Assert.Contains("MP001", artErr.Message);

        // Contract-level async audit & assert_privacy_clean
        using var chain = MoonproofSdk.Simulator();
        var ownerId = CompactCrypto.PersistentHash(new[] { Enumerable.Repeat((byte)0x42, 32).ToArray() });
        using var cleanContract = await chain.DeployArtifactWith(
            cleanArt,
            new DeployOptions(null, RuntimeValues.Bytes(ownerId), null),
            null
        );
        using var leakyContract = await chain.DeployArtifact(leakyArt);

        var cleanContractReport = await cleanContract.AuditAsync();
        Assert.True(cleanContractReport.Clean);
        Assert.Empty(cleanContractReport.Findings);
        Assert.True((await cleanContract.AssertPrivacyCleanAsync()).Clean);

        var leakyContractReport = await leakyContract.StaticAuditAsync();
        Assert.False(leakyContractReport.Clean);
        Assert.Contains(leakyContractReport.Findings, f => f.RuleId == "MP001");

        var contractErr = await Assert.ThrowsAsync<TestkitException.Verify>(
            () => leakyContract.AssertPrivacyCleanAsync()
        );
        Assert.Contains("MP001", contractErr.Message);
    }

    // =========================================================================
    // 5. 5D Profiler + Cheatcodes (`WarpAsync`, `DealAsync`, `ScopedPrankAsync`, `BeginSnapshotAsync`)
    // =========================================================================

    [Fact]
    public async Task ProfilerAndCheatcodes_WarpDealScopedPrankAndBeginSnapshot() {
        using var chain = MoonproofSdk.Simulator();
        var bob = chain.Account("bob");
        var bobHolder = chain.HolderForAccount("bob");
        var aliceHolder = chain.HolderForAccount("alice");

        // 1. `WarpAsync` unlocks `timelock` at an exact Unix timestamp
        var startNow = await chain.Now();
        var unlockAt = startNow + 3_600;
        var nextNonce = new WitnessMap().WithPrivateState("nextNonce", (_, ps) => {
            var n = ps.AsInt64();
            return new WitnessInvocation(RuntimeValues.Int(n), RuntimeValues.Int(n + 1));
        });

        using var timelockArt = LoadContractFixture("timelock");
        using var timelock = await chain.DeployArtifactWith(
            timelockArt,
            new DeployOptions(null, RuntimeValues.Int(unlockAt), RuntimeValues.Int(0)),
            nextNonce
        );
        await Assert.ThrowsAsync<TestkitException.Reverted>(() => timelock.CallAsync("open"));

        await chain.WarpAsync(unlockAt + 1);
        Assert.Equal(unlockAt + 1, await chain.Now());
        await timelock.CallAsync("open");
        Assert.Equal(1, await timelock.ReadInt64Async("opened"));

        // 2. `DealAsync` + `PrankAsync` + `ScopedPrankAsync` + `WithPrankAsync`
        using var depositArt = LoadContractFixture("token_deposit");
        using var deposit = await chain.DeployArtifact(depositArt);

        await chain.DealAsync("bob", 500UL);
        Assert.Equal("500", await chain.Balance(bobHolder, null));

        // Re-dealing replaces balance instead of adding
        await chain.DealAsync(bobHolder, "300");
        Assert.Equal("300", await chain.Balance(bobHolder, null));
        Assert.Equal("0", await chain.Balance(aliceHolder, null));

        // Without prank, alice has 0 NIGHT -> fails
        await Assert.ThrowsAnyAsync<TestkitException>(
            () => deposit.CallAsync("deposit", DummyShieldedCoin(10), RuntimeValues.Int(100))
        );

        // One-shot `PrankAsync`
        await chain.PrankAsync(bob);
        await deposit.CallAsync("deposit", DummyShieldedCoin(10), RuntimeValues.Int(100));
        Assert.Equal("200", await chain.Balance(bobHolder, null));

        // Next call reverts to alice -> fails again
        await Assert.ThrowsAnyAsync<TestkitException>(
            () => deposit.CallAsync("deposit", DummyShieldedCoin(10), RuntimeValues.Int(100))
        );

        // `await using (await chain.ScopedPrankAsync(bob))` applies across calls and stops on dispose
        await using (await chain.ScopedPrankAsync(bob)) {
            await deposit.CallAsync("deposit", DummyShieldedCoin(10), RuntimeValues.Int(100));
            await deposit.CallAsync("deposit", DummyShieldedCoin(10), RuntimeValues.Int(100));
        }
        Assert.Equal("0", await chain.Balance(bobHolder, null));

        // After disposal, prank is cleared: even after dealing bob 100 NIGHT, alice cannot spend it
        await chain.DealAsync(bobHolder, 100UL);
        await Assert.ThrowsAnyAsync<TestkitException>(
            () => deposit.CallAsync("deposit", DummyShieldedCoin(10), RuntimeValues.Int(100))
        );

        // Closure `WithPrankAsync`
        await chain.WithPrankAsync("bob", async () => {
            await deposit.CallAsync("deposit", DummyShieldedCoin(10), RuntimeValues.Int(100));
        });
        Assert.Equal("0", await chain.Balance(bobHolder, null));

        // 3. `await using (await chain.BeginSnapshotAsync())` and `WithSnapshotAsync<T>`
        using var counterArt = LoadContractFixture("counter");
        using var counter = await chain.DeployArtifact(counterArt);

        await using (await chain.BeginSnapshotAsync()) {
            await counter.CallAsync("increment");
            await counter.CallAsync("increment");
            Assert.Equal(2, await counter.ReadInt64Async("round"));
        }
        Assert.Equal(0, await counter.ReadInt64Async("round"));

        var insideRound = await chain.WithSnapshotAsync(async () => {
            await counter.CallAsync("increment");
            return await counter.ReadInt64Async("round");
        });
        Assert.Equal(1, insideRound);
        Assert.Equal(0, await counter.ReadInt64Async("round"));

        // 4. 5D Profiler: Summary, Table, JSON, and Reset
        var summary = await chain.ProfilerSummaryAsync();
        Assert.NotEmpty(summary);
        Assert.All(summary, row => {
            Assert.False(string.IsNullOrWhiteSpace(row.AvgComputeTime));
            Assert.False(string.IsNullOrWhiteSpace(row.AvgReadTime));
            Assert.False(string.IsNullOrWhiteSpace(row.AvgBytesWritten));
            Assert.False(string.IsNullOrWhiteSpace(row.AvgBytesDeleted));
        });

        var table = await chain.ProfilerTableAsync();
        Assert.Contains("Contract", table);
        Assert.Contains("timelock", table);
        Assert.Contains("counter", table);

        var json = await chain.ProfilerJsonAsync();
        using var doc = JsonDocument.Parse(json);
        Assert.True(doc.RootElement.GetProperty("total_calls").GetUInt64() >= 6);
        Assert.True(doc.RootElement.GetProperty("total_failures").GetUInt64() >= 3);

        await chain.ResetProfilerAsync();
        Assert.Empty(await chain.ProfilerSummaryAsync());
    }

    // =========================================================================
    // 6. Stateful `chain.Invariants()` passing + failing/shrunk counterexample
    // =========================================================================

    [Fact]
    public async Task InvariantSuite_PassesValidCampaignAndShrinksFailingCounterexample() {
        using var vaultArt = LoadShieldedVaultArtifact();
        var ownerSk = Enumerable.Repeat((byte)0x42, 32).ToArray();
        var forgedSk = Enumerable.Repeat((byte)0x99, 32).ToArray();
        var ownerId = CompactCrypto.PersistentHash(new[] { ownerSk });

        // --- Part A: Passing campaign with reverts ignored ---
        using (var chain = MoonproofSdk.Simulator()) {
            using var vault = await chain.DeployArtifactWith(
                vaultArt,
                new DeployOptions(null, RuntimeValues.Bytes(ownerId), null),
                null
            );
            await vault.SetWitnessAsync("wit_guard_sk", ownerSk);

            var passReport = await chain.Invariants()
                .Action("deposit", 4, async seed => {
                    var amount = (seed % 10) + 1;
                    await vault.CallAsync("deposit", RuntimeValues.Int(amount));
                    return $"amount={amount}";
                })
                .Action("forged_deposit", 2, async seed => {
                    var amount = (seed % 5) + 1;
                    await using (await vault.ScopedWitnessAsync("wit_guard_sk", forgedSk)) {
                        await vault.CallAsync("deposit", RuntimeValues.Int(amount));
                    }
                })
                .Invariant("total_bounded", async () => {
                    var total = await vault.ReadInt64Async("total");
                    if (total < 0 || total > 500) {
                        throw new InvalidOperationException($"unexpected total {total}");
                    }
                })
                .RunAsync(runs: 16, depth: 8, seed: 42);

            passReport.EnsurePassed();
            Assert.True(passReport.Passed);
            Assert.Equal(16u, passReport.RunsExecuted);
            Assert.True(passReport.RevertsIgnored > 0);
            Assert.Null(passReport.Failure);
            Assert.Equal(0, await vault.ReadInt64Async("total"));
        }

        // --- Part B: Failing campaign with delta-debugged shrunk counterexample + StateDiffs ---
        using (var chain = MoonproofSdk.Simulator()) {
            using var vault = await chain.DeployArtifactWith(
                vaultArt,
                new DeployOptions(null, RuntimeValues.Bytes(ownerId), null),
                null
            );
            await vault.SetWitnessAsync("wit_guard_sk", ownerSk);

            var failReport = await chain.Invariants()
                .Action("small_deposit", 3, async seed => {
                    var amount = (seed % 5) + 1;
                    await vault.CallAsync("deposit", RuntimeValues.Int(amount));
                    return $"amount={amount}";
                })
                .Action("large_deposit", 2, async seed => {
                    var amount = 15 + (seed % 11);
                    await vault.CallAsync("deposit", RuntimeValues.Int(amount));
                    return $"amount={amount}";
                })
                .Action("forged_deposit", 2, async seed => {
                    var amount = (seed % 10) + 1;
                    await using (await vault.ScopedWitnessAsync("wit_guard_sk", forgedSk)) {
                        await vault.CallAsync("deposit", RuntimeValues.Int(amount));
                    }
                })
                .Invariant("total_below_40", async () => {
                    var total = await vault.ReadInt64Async("total");
                    if (total >= 40) {
                        throw new InvalidOperationException($"vault total reached {total} >= 40");
                    }
                })
                .RunAsync(runs: 20, depth: 12, seed: 0xDEAD_BEEF, maxShrinkSteps: 64);

            Assert.False(failReport.Passed);
            Assert.Throws<InvalidOperationException>(() => failReport.EnsurePassed());

            Assert.NotNull(failReport.Failure);
            var failure = failReport.Failure!;
            Assert.Equal("total_below_40", failure.InvariantName);
            Assert.NotEmpty(failure.MinimalSequence);
            Assert.True(failure.MinimalSequence.Length <= failure.OriginalSequence.Length);
            Assert.All(failure.MinimalSequence, step => Assert.False(step.Reverted));

            var vaultDiff = Assert.Single(failure.StateDiffs, d => d.ContractName == "shielded_vault");
            Assert.Contains(vaultDiff.Changes, c => c.Field == "total");

            Assert.Contains("FAIL: invariant `total_below_40`", failReport.Pretty);
            Assert.Contains("shielded_vault", failReport.Pretty);

            // Chain is restored to baseline after shrinking
            Assert.Equal(0, await vault.ReadInt64Async("total"));
        }
    }

    // =========================================================================
    // 7. ContractHandleBase Foundry forwarding coverage
    // =========================================================================

    [Fact]
    public async Task ContractHandleBase_ExposesAllFoundryHelpers() {
        using var chain = MoonproofSdk.Simulator();
        using var vaultArt = LoadShieldedVaultArtifact();
        var ownerSk = Enumerable.Repeat((byte)0x42, 32).ToArray();
        var ownerId = CompactCrypto.PersistentHash(new[] { ownerSk });

        var raw = await chain.DeployArtifactWith(
            vaultArt,
            new DeployOptions(null, RuntimeValues.Bytes(ownerId), null),
            null
        );
        using var handle = new TypedVaultHandle(raw);

        Assert.True((await handle.AuditAsync()).Clean);
        Assert.True((await handle.AssertPrivacyCleanAsync()).Clean);

        await using (await handle.ScopedWitnessAsync("wit_guard_sk", ownerSk)) {
            using var diffResult = await handle.TxWithDiffAsync("deposit", RuntimeValues.Int(9));
            var diff = Assert.Single(diffResult.Diffs, d => d.ContractName == "shielded_vault");
            Assert.Contains(diff.Changes, c => c.Field == "total" && c.After == "9");
            Assert.Single(await handle.WitnessCallsAsync());
        }

        Assert.Empty(await handle.WitnessCallsAsync());
    }
}
