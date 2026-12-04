---
title: Python, Go, Kotlin, Swift, C# & Ruby SDKs
description: UniFFI-backed Moonproof SDKs for Python, Go, Kotlin, Swift, C#/.NET, and Ruby with prebuilt native binaries, ergonomic simulator testing, live ZKIR v3.2 checks, layered witnesses, state diffs, privacy audits, 5D profiling, and stateful invariant fuzzing.
---

# Python, Go, Kotlin, Swift, C# & Ruby SDKs

All six UniFFI host languages ship prebuilt native binaries for Linux (`x86_64`, `aarch64`), macOS (`x86_64`, `arm64`), and Windows (`x86_64`). Every language binds directly to `moonproof-testkit` from compiled `contract.mpir` (`MoonIr`) artifacts — delivering the same simulator, live ZKIR v3.2 verification, layered dynamic witnesses, state diffs, `MP001`–`MP005` privacy auditing, 5D profiling, cheatcodes, and pull-stepper `InvariantSession` fuzzing with zero cross-FFI callback re-entrancy.

Every language works identically with `moonproof init --language <lang>`, `moonproof build`, `moonproof test --coverage --privacy-audit=fail`, and `moonproof check`.

## Simulator API Quick Reference

| Language | Execution Mode | ZKIR v3.2 Check | Scoped Witness / Prank / Snapshot | Diffs, Audit & Profiler | Invariant Fuzzing |
| --- | --- | --- | --- | --- | --- |
| **Python** | Sync (`Chain`) & Async (`AsyncChain`) | `simulator(zkir_check=True)` / `set_zkir_check(True)` | `with contract.witness(...)`, `with chain.prank_scope(...)`, `with chain.snapshot_scope()` | `tx_with_diff`, `diff_since`, `assert_privacy_clean`, `profiler_table` | `@suite.action` / `@suite.invariant` decorators |
| **Go** | Sync (`*Chain`) | `NewSimulator(WithZkirCheck(true))` / `WithZkirCheck` | `WithWitness`, `WithPrank`, `WithSnapshot` | `TxWithDiff`, `DiffSinceSync`, `Audit`, `ProfilerTableSync` | Fluent `chain.Invariants()` + `TestingTB` `Require*` |
| **Kotlin** | Coroutines (`suspend`) | `chain.setZkirCheck(true)` | `withWitness("k" to v)`, `withPrank`, `withSnapshot` | `txWithDiff`, `diffSince`, `assertPrivacyClean`, `profilerTable` | `@DslMarker` `chain.invariants { action {} invariant {} }` |
| **Swift** | Structured `async/throws` | `try chain.setZkirCheck(enabled: true)` | `withWitness`, `withPrank`, `withSnapshot` | `txWithDiff`, `diffSince`, `assertPrivacyClean`, `profilerTable` | `@resultBuilder` `chain.invariants { Action {} Invariant {} }` |
| **C# / .NET** | Async `Task` + `IAsyncDisposable` | `chain.SetZkirCheck(true)` | `ScopedWitnessAsync`, `ScopedPrankAsync`, `BeginSnapshotAsync` | `TxWithDiffAsync`, `DiffSinceAsync`, `AssertPrivacyCleanAsync`, `ProfilerTableAsync` | Fluent `chain.Invariants().RunAsync(...)` + `EnsurePassed()` |
| **Ruby** | Sync (block `ensure`) | `chain.zkir_check = true` | `with_witness`, `with_prank`, `with_snapshot` | `tx_with_diff`, `diff_since`, `assert_privacy_clean!`, `profiler_table` | `instance_eval` block & fluent `chain.invariants` |

---

## Python

- **Install:** `pip install moonproof`
- **Scaffold & Codegen:** `moonproof init my-app --language python` · `moonproof codegen --lang python --out managed/counter/contract`
- **Modes:** Synchronous `Chain` / `Contract` (ideal for `pytest` and `unittest`) and asynchronous `AsyncChain` / `AsyncContract` (`moonproof.async_simulator(...)`) for `asyncio`.

```python title="tests/test_simulator.py"
import unittest
import moonproof


class SimulatorTest(unittest.TestCase):
    def test_simulator_workflow(self) -> None:
        # 1. Live ZKIR v3.2 verification enabled on simulator construction
        chain = moonproof.simulator(zkir_check=True)
        counter = chain.deploy(moonproof.load("managed/counter"))
        registry = chain.deploy(moonproof.load("managed/registry"), private_state=0)

        # 2. Structured state diffs + ZKIR check reports on receipts
        res = counter.tx_with_diff("increment")
        self.assertEqual(len(res.receipt.zkir_reports), 1)
        self.assertEqual(res.diffs[0].changes[0].after, "1")

        # 3. Scoped witness overrides (always reverts on exit or exception)
        registry.set_witness("localCount", 10)
        with registry.witness(localCount=999):
            self.assertEqual(registry.call("incrementBy", 2), 999)
        self.assertEqual(registry.call("incrementBy", 1), 10)

        # 4. Static MP001-MP005 privacy audit & 5D profiler table
        moonproof.assert_privacy_clean(counter)
        print(chain.profiler_table())

        # 5. Cheatcodes: warp, deal, prank_scope, snapshot_scope
        chain.deal("bob", 300)
        chain.warp(chain.now() + 3_600)
        with chain.prank_scope("bob"):
            pass
        with chain.snapshot_scope():
            counter.call("increment")
            self.assertEqual(counter.read("round"), 2)
        self.assertEqual(counter.read("round"), 1)

        # 6. Stateful invariant fuzzing with decorator DSL
        suite = chain.invariants()

        @suite.action(weight=3)
        def inc(seed: int) -> str:
            counter.call("increment")
            return f"seed={seed}"

        @suite.invariant
        def round_bounded() -> bool:
            return counter.read("round") <= 20

        report = suite.run(runs=16, depth=8, seed=42)
        moonproof.assert_invariants_hold(report)
```

For `asyncio` suites, swap in `moonproof.async_simulator(zkir_check=True)` and use `async with chain.snapshot_scope():`, `async with registry.witness(...):`, `async with chain.prank_scope("bob"):`, and `async def` `@suite.action` / `@suite.invariant` callbacks.

---

## Go

- **Install:** `go get github.com/salamaashoush/moonproof-go`
- **Scaffold & Codegen:** `moonproof init my-app --language go` · `moonproof build` emits Go bindings into `managed/<name>/contract/` by default (override with `moonproof codegen --lang go --out contracts`)
- **Modes:** Synchronous `*Chain` and `*Contract` with functional options (`WithZkirCheck`), `defer`-safe scopes, and zero-dependency `TestingTB` assertions (`RequirePrivacyClean`, `RequireZkirPassed`, `RequireInvariants`, `RequireRevert`).

```go title="simulator_test.go"
package contracts_test

import (
	"fmt"
	"testing"

	moonproof "github.com/salamaashoush/moonproof-go"
)

func TestSimulatorWorkflow(t *testing.T) {
	// 1. Live ZKIR v3.2 verification via functional option
	chain, err := moonproof.NewSimulator(moonproof.WithZkirCheck(true))
	if err != nil {
		t.Fatal(err)
	}
	defer chain.Destroy()

	counterArt, err := moonproof.Load("managed/counter")
	if err != nil {
		t.Fatal(err)
	}
	defer counterArt.Destroy()

	counter, err := chain.DeployArtifactSync(counterArt)
	if err != nil {
		t.Fatal(err)
	}
	defer counter.Destroy()

	// 2. TxWithDiff + zero-dep TestingTB ZKIR and privacy assertions
	res, err := counter.TxWithDiff("increment")
	if err != nil {
		t.Fatal(err)
	}
	defer res.Receipt.Destroy()

	moonproof.RequireZkirPassed(t, res.Receipt)
	moonproof.RequirePrivacyClean(t, counter)

	// 3. Scoped WithWitness, WithPrank, and WithSnapshot
	bob, _ := chain.Account("bob")
	_ = chain.DealAccount("bob", "300", nil)
	_ = chain.WithPrank(bob, func() error {
		return nil
	})
	_ = chain.WithSnapshot(func() error {
		_, err := counter.CallSync("increment", []moonproof.RuntimeValue{})
		return err
	})

	// 4. Scoped witness override on a contract with witnesses
	regArt, _ := moonproof.Load("managed/registry")
	defer regArt.Destroy()
	reg, _ := chain.DeployArtifactSync(regArt)
	defer reg.Destroy()
	_ = reg.WithWitness(map[string]any{"localCount": uint64(555)}, func() error {
		_, callErr := reg.CallSync("incrementBy", []moonproof.RuntimeValue{moonproof.ValInt(1)})
		return callErr
	})

	// 5. Fluent stateful invariant fuzzing + RequireInvariants
	report, err := chain.Invariants().
		Action("increment", 3, func(seed uint64) (string, error) {
			_, callErr := counter.CallSync("increment", []moonproof.RuntimeValue{})
			return fmt.Sprintf("seed=%d", seed), callErr
		}).
		Invariant("round_bounded", func() error {
			round, readErr := counter.ReadInt("round")
			if readErr != nil {
				return readErr
			}
			if round > 100 {
				return fmt.Errorf("round=%d exceeded 100", round)
			}
			return nil
		}).
		Run(moonproof.InvariantConfig{Runs: 16, Depth: 8, Seed: 42, MaxShrinkSteps: 64})
	if err != nil {
		t.Fatal(err)
	}
	moonproof.RequireInvariants(t, report)

	// 6. 5D profiler table & revert helper
	table, _ := chain.ProfilerTableSync()
	t.Log("\n" + table)
	moonproof.RequireRevert(t, fmt.Errorf("still locked"), "still locked")
}
```

---

## Kotlin

- **Install:** `io.github.salamaashoush:moonproof` (Maven Central single multi-platform JAR)
- **Scaffold & Codegen:** `moonproof init my-app --language kotlin` · `moonproof codegen --lang kotlin --out src/main/kotlin/contracts`
- **Modes:** Suspend-first `Chain` and `Contract` designed for `kotlinx.coroutines`, `AutoCloseable` (`simulator().use { ... }`), and a `@DslMarker`-scoped `chain.invariants { ... }` DSL.

```kotlin title="src/test/kotlin/SimulatorTest.kt"
import io.moonproof.load
import io.moonproof.simulator
import kotlinx.coroutines.runBlocking
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class SimulatorTest {
    @Test
    fun simulatorWorkflow() = runBlocking {
        simulator().use { chain ->
            chain.setZkirCheck(true)

            val counter = chain.deploy(load("managed/counter"), account = "alice")
            val registry = chain.deploy(load("managed/registry"), account = "alice", privateState = 10)

            // 1. Structured state diffs + live ZKIR v3.2 verification
            val (receipt, diffs) = counter.txWithDiff("increment")
            assertEquals(1, receipt.zkirReports().size)
            assertEquals("1", diffs.first().changes.first().after)

            // 2. Pair-scoped dynamic witness overrides (reverts even on throw)
            val observed = registry.withWitness("localCount" to 777) {
                registry.call("incrementBy", 1)
            }
            assertEquals("777", observed.toString())

            // 3. Static MP001-MP005 privacy audit & 5D profiler
            assertTrue(counter.assertPrivacyClean().clean)
            println(chain.profilerTable())

            // 4. Cheatcodes: warp, deal, withPrank, withSnapshot
            val bob = chain.account("bob")
            chain.deal(bob, 300L)
            chain.warp(chain.now() + 3_600uL)
            chain.withPrank(bob) { /* executes as bob */ }

            val inside = chain.withSnapshot {
                counter.call("increment")
                counter.readLong("round")
            }
            assertEquals(2L, inside)
            assertEquals(1L, counter.readLong("round"))

            // 5. @DslMarker stateful invariant fuzzing
            val report = chain.invariants(runs = 16, depth = 8, seed = 42L, maxShrinkSteps = 64) {
                action("increment", weight = 3) { seed ->
                    counter.call("increment")
                    "seed=$seed"
                }
                invariant("round_bounded") {
                    val round = counter.readLong("round")
                    check(round in 0L..100L) { "unexpected round $round" }
                }
            }
            assertTrue(report.passed, report.pretty)
        }
    }
}
```

---

## Swift

- **Install (SwiftPM):** `https://github.com/salamaashoush/moonproof-swift.git` (bundles macOS XCFramework)
- **Scaffold & Codegen:** `moonproof init my-app --language swift` · `moonproof codegen --lang swift --out Sources/Contracts`
- **Modes:** Structured `async`/`throws` concurrency, `@resultBuilder` (`InvariantSuiteBuilder`) declarative fuzzing alongside fluent `InvariantSuite`, and `MoonproofContractHandle` extensions.

:::info Transparent Large-Stack Dispatch on macOS
Swift's cooperative thread pool defaults to a 512 KiB stack on macOS, which is too small for Halo2 / ZKIR v3.2 circuit synthesis. The Swift SDK transparently dispatches circuit calls (`tx`, `txWithDiff`, `callWithDiff`) onto a dedicated 8 MiB stack worker thread (`runOnLargeStack`) so `setZkirCheck(enabled: true)` works out of the box with zero configuration.
:::

```swift title="Tests/SimulatorTests.swift"
import XCTest
import Moonproof

final class SimulatorTests: XCTestCase {
    func testSimulatorWorkflow() async throws {
        let chain = try simulator()
        try chain.setZkirCheck(enabled: true)

        let counter = try await chain.deploy(try Moonproof.load("managed/counter"))
        let registry = try await chain.deploy(try Moonproof.load("managed/registry"), privateState: 10)

        // 1. Structured state diffs + live ZKIR v3.2 check
        let res = try await counter.txWithDiff("increment")
        XCTAssertEqual(res.receipt.zkirReports().count, 1)
        XCTAssertEqual(res.diffs.first?.change(for: "round")?.after, "1")

        // 2. Scoped dynamic witness overrides (reverts on return or throw)
        let observed = try await registry.withWitness(["localCount": 777]) {
            try await registry.call("incrementBy", 1)
        }
        XCTAssertEqual(observed.int64Value, 777)

        // 3. Static privacy audit & 5D profiler
        let audit = try await counter.assertPrivacyClean()
        XCTAssertTrue(audit.isClean)
        print(try await chain.profilerTable())

        // 4. Cheatcodes: warp, deal, withPrank, withSnapshot
        let bob = try chain.account(name: "bob")
        let bobHolder = try chain.holderForAccount(name: "bob")
        try await chain.deal(bobHolder, amount: 300)
        try await chain.warp(to: (try await chain.now()) + 3_600)
        try await chain.withPrank(bob) { /* executes as bob */ }

        let inside = try await chain.withSnapshot {
            _ = try await counter.call("increment")
            return try await counter.readInt64("round")
        }
        XCTAssertEqual(inside, 2)
        let after = try await counter.readInt64("round")
        XCTAssertEqual(after, 1)

        // 5. @resultBuilder stateful invariant fuzzing
        let report = try await chain.invariants(runs: 16, depth: 8, seed: 42, maxShrinkSteps: 64) {
            Action("increment", weight: 3) { seed in
                _ = try await counter.call("increment")
                return "seed=\(seed)"
            }
            Invariant("round_bounded") {
                let round = try await counter.readInt64("round")
                try invariantAssert(round <= 100, "unexpected round \(round)")
            }
        }
        XCTAssertTrue(report.isOk, report.pretty)
    }
}
```

---

## C# and .NET

- **Install:** `dotnet add package Moonproof` (NuGet RID-packed native libraries)
- **Scaffold & Codegen:** `moonproof init my-app --language csharp` · `moonproof codegen --lang csharp --out src/Contracts`
- **Modes:** Async `Task` APIs with `IAsyncDisposable` resource scopes (`BeginSnapshotAsync`, `ScopedPrankAsync`, `ScopedWitnessAsync`), `ContractHandleBase` forwarding, and transparent 8 MB `NativeStackGuard` dispatch on macOS for live ZKIR v3.2 checks.

```csharp title="Tests/SimulatorTests.cs"
using System;
using System.Threading.Tasks;
using Moonproof;
using uniffi.moonproof;
using Xunit;

public sealed class SimulatorTests {
    [Fact]
    public async Task SimulatorWorkflow() {
        using var chain = MoonproofSdk.Simulator();
        chain.SetZkirCheck(true);

        // Resolve project contracts by name via `moonproof.toml` / `MOONPROOF_PROJECT_ROOT`
        // (relative `MoonproofSdk.Load("managed/counter")` fails under `dotnet test`,
        // where CWD is `tests/bin/Debug/net8.0/`; when loading artifacts directly, join
        // with `Environment.GetEnvironmentVariable("MOONPROOF_PROJECT_ROOT")`).
        using var counter = await chain.Deploy("counter");
        using var registry = await chain.Deploy("registry");

        // 1. Structured state diffs + live ZKIR v3.2 verification
        using var outcome = await counter.TxWithDiffAsync("increment");
        Assert.Single(outcome.Receipt.ZkirReports());
        Assert.Equal("1", outcome.Diffs[0].Changes[0].After);

        // 2. IAsyncDisposable witness scope (`await using`)
        await using (await registry.ScopedWitnessAsync("localCount", 777UL)) {
            var observed = await registry.CallAsync("incrementBy", RuntimeValues.Int(1));
            Assert.Equal(777, observed.AsInt64());
        }

        // 3. Static MP001-MP005 privacy audit & 5D profiler
        Assert.True((await counter.AssertPrivacyCleanAsync()).Clean);
        var table = await chain.ProfilerTableAsync();
        Assert.Contains("counter", table);

        // 4. Cheatcodes with `await using` scopes (`ScopedPrankAsync`, `BeginSnapshotAsync`)
        var bob = chain.Account("bob");
        await chain.DealAsync("bob", 300UL);
        await chain.WarpAsync((await chain.Now()) + 3_600);

        await using (await chain.ScopedPrankAsync(bob)) {
            // All calls in this block execute with `bob` as the caller.
        }

        await using (await chain.BeginSnapshotAsync()) {
            await counter.CallAsync("increment");
            Assert.Equal(2, await counter.ReadInt64Async("round"));
        }
        Assert.Equal(1, await counter.ReadInt64Async("round"));

        // 5. Fluent stateful invariant fuzzing + `EnsurePassed()`
        var report = await chain.Invariants()
            .Action("increment", 3, async seed => {
                await counter.CallAsync("increment");
                return $"seed={seed}";
            })
            .Invariant("round_bounded", async () => {
                var round = await counter.ReadInt64Async("round");
                if (round > 100) {
                    throw new InvalidOperationException($"unexpected round {round}");
                }
            })
            .RunAsync(runs: 16, depth: 8, seed: 42, maxShrinkSteps: 64);

        report.EnsurePassed();
    }
}
```

---

## Ruby

- **Install:** `gem install moonproof` (RubyGems platform gems)
- **Scaffold & Codegen:** `moonproof init my-app --language ruby` · `moonproof build` emits Ruby bindings into `managed/<name>/contract/` by default (override with `moonproof codegen --lang ruby --out lib/contracts`)
- **Modes:** Synchronous Ruby facade with `ensure`-backed resource blocks (`with_witness`, `with_prank`, `with_snapshot`), bang privacy assertions (`assert_privacy_clean!`), and both `instance_eval` block and fluent chaining DSLs for `chain.invariants`.

```ruby title="test/simulator_test.rb"
require "minitest/autorun"
require "moonproof"

class SimulatorTest < Minitest::Test
  def test_simulator_workflow
    chain = Moonproof.simulator
    chain.zkir_check = true

    counter = chain.deploy(Moonproof.load("managed/counter"))
    registry = chain.deploy(Moonproof.load("managed/registry"), private_state: 10)

    # 1. Structured state diffs + live ZKIR v3.2 verification
    res = counter.tx_with_diff("increment")
    assert_equal 1, res.receipt.zkir_reports.length
    assert_equal "1", res.diffs.first.changes.first.after

    # 2. Block-scoped witness override (always reverts in `ensure`)
    observed = registry.with_witness(localCount: 777) do
      registry.call("incrementBy", 2)
    end
    assert_equal 777, observed

    # 3. Static MP001-MP005 privacy audit & 5D profiler
    assert counter.assert_privacy_clean!.clean?
    puts chain.profiler_table

    # 4. Cheatcodes: warp, deal, with_prank, with_snapshot
    bob = chain.account("bob")
    chain.deal(bob, 300)
    chain.warp(chain.now + 3_600)
    chain.with_prank(bob) { |_acc| }

    inside = chain.with_snapshot do
      counter.call("increment")
      counter.read("round")
    end
    assert_equal 2, inside
    assert_equal 1, counter.read("round")

    # 5. Stateful invariant fuzzing (`instance_eval` block DSL)
    report = chain.invariants(runs: 16, depth: 8, seed: 42, max_shrink_steps: 64) do
      action("increment", weight: 3) do |seed|
        counter.call("increment")
        "seed=#{seed}"
      end

      invariant("round_bounded") do
        counter.read("round") <= 100
      end
    end
    assert report.passed?, report.pretty
  end
end
```

---

## Full Runtime, Wallet, Prover & Indexer Surface

Beyond the simulator and invariant testing DSL shown above, every UniFFI language package (Python, Go, Kotlin, Swift, C#, and Ruby) binds the full `moonproof-ffi` production lifecycle surface from the same native binary:

| Capability | Exported Surface | What It Provides |
| --- | --- | --- |
| **Local Halo2 Prover** | `Prover` | In-process Halo2/ZKIR proving (`prove_preimage`), circuit `k` inspection, and SRS parameter fetching (`fetch_srs`) without a separate proof server. |
| **HD Wallet & Sub-Wallets** | `Wallet` | BIP39/HD derivation, Bech32m addresses, shielded / unshielded / DUST sub-wallet state folding, transfer recipe building, and fee balancing. |
| **Indexer Queries & Streams** | `IndexerClient` | Read-only GraphQL v4 HTTP queries and resumable GraphQL WebSocket subscriptions for blocks, contract actions, shielded/unshielded transactions, and DUST events. |
| **Node RPC Client** | `NodeClient` | Direct Substrate/Polkadot Midnight node submission and transaction lifecycle event streaming. |
| **Keystore & Custom Signers** | `keystore_*` / `Keystore*` functions, `SecretBytes`, `SigningProvider` | Module/package-level encrypted keystore functions (`keystore_create`, `keystore_read`, `keystore_list`, `keystore_delete` in Python/Ruby; `KeystoreCreate`, `KeystoreDelete` in Go; `keystoreCreate` in Kotlin/Swift/C#), opaque `SecretBytes` handles (secrets never cross FFI as plain records), and host-implemented `SigningProvider` callbacks. |
| **Atomic Batches & Maintenance** | `chain.batch()` / `BatchAsync` / `begin_batch*`, `Contract` maintenance & `submit_*_tx` functions | Multi-call atomic transaction batching via `chain.batch()` (Python, Go `chain.Batch`, Kotlin, Swift, Ruby), `chain.BatchAsync` (C#), or low-level `begin_batch` / `begin_batch_sync` / `call_in_batch` / `commit_batch` / `abort_batch`; contract verifier-key rotation and authority replacement via `Contract` methods (`remove_verifier_key`, `insert_verifier_key`, `replace_authority`) and live-network `submit_insert_verifier_key_tx` / `submit_remove_verifier_key_tx` / `submit_replace_authority_tx` functions. |
| **Off-Chain Crypto & Coverage** | `CompactCrypto` (Python, Kotlin, Swift, C#, Ruby), `Compact*` functions (Go), `flush_coverage` | Compact-compatible hashing, commitments, and Merkle proof helpers off-chain (exposed as `CompactCrypto` in Python/Kotlin/Swift/C#/Ruby and as top-level `CompactPersistentHash` / `CompactTransientHash` / `CompactMerkleTreePathBytes32` functions in Go), plus explicit `flush_coverage` (`FlushCoverage` / `flushCoverage`) for multi-process deep IR coverage aggregation. |

---

## Developing Against a Local Moonproof Checkout

To build and test against unreleased local FFI bindings from a Moonproof repository checkout:

```bash title="Terminal"
scripts/generate-ffi-packages.sh
```

Point your build tool at the generated `bindings/ffi` output: export `MOONPROOF_FFI_PACKAGES=/path/to/moonproof/bindings/ffi` for JVM, Apple, .NET, and Ruby toolchains; install the wheel directory with `pip install /path/to/moonproof/bindings/ffi/python`; or add a `replace github.com/salamaashoush/moonproof-go => /path/to/moonproof/bindings/ffi/go` directive to `go.mod`.
