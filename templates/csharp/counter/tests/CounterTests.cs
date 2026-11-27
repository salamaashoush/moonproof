// Simulator and network tests for the counter contract.
//
// Run via `moonproof test` (or `moonproof test --coverage` for circuit coverage).
// Switch chains without editing tests via `moonproof test --chain localdev --wallet dev`.

using System.Threading.Tasks;
using Moonproof;
using Xunit;

namespace CounterTests;

public class CounterTest {
    [Fact]
    public async Task StartsAtZero() {
        using var chain = await MoonproofSdk.ChainFromEnvAsync();
        using var counter = await chain.Deploy("counter");
        Assert.Equal(0L, await counter.ReadInt64Async("round"));
    }

    [Fact]
    public async Task IncrementAdvancesRound() {
        using var chain = await MoonproofSdk.ChainFromEnvAsync();
        using var counter = await chain.Deploy("counter");
        await counter.CallAsync("increment");
        await counter.CallAsync("increment");
        Assert.Equal(2L, await counter.ReadInt64Async("round"));
    }

    [Fact]
    public async Task AnyoneMayIncrement() {
        using var chain = await MoonproofSdk.ChainFromEnvAsync();
        using var counter = await chain.Deploy("counter");
        using var bob = counter.AsAccount("bob");
        await bob.CallAsync("increment");
        Assert.Equal(1L, await counter.ReadInt64Async("round"));
    }

    [Fact]
    public async Task SnapshotAndRevert() {
        using var chain = MoonproofSdk.Simulator();
        using var counter = await chain.Deploy("counter");
        await chain.WithSnapshotAsync(async () => {
            await counter.CallAsync("increment");
            Assert.Equal(1L, await counter.ReadInt64Async("round"));
        });
        Assert.Equal(0L, await counter.ReadInt64Async("round"));
    }
}
