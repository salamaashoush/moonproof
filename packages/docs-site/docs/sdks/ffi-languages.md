# Python, Go, Kotlin, Swift, C# & Ruby SDKs

All six UniFFI host languages ship prebuilt native binaries for Linux (`x86_64`, `aarch64`), macOS (`x86_64`, `arm64`), and Windows (`x86_64`), and share the exact same simulator, snapshot, account impersonation, and network API.

Every language works identically with `moonproof init --language <lang>`, `moonproof build`, `moonproof test --coverage --privacy-audit=fail`, and `moonproof check`.

## Python

- **Package:** `moonproof` on PyPI (`pip install moonproof`)
- **Scaffold:** `moonproof init my-app --language python`

```python
import unittest
import moonproof
from managed.counter.contract.counter import Counter


class CounterTest(unittest.TestCase):
    def test_increment_and_impersonate(self) -> None:
        chain = moonproof.chain_from_env()
        counter = Counter.deploy(chain)
        self.assertEqual(counter.read_round(), 0)

        counter.as_("bob").increment()
        self.assertEqual(counter.read_round(), 1)

    def test_snapshot_and_revert(self) -> None:
        chain = moonproof.simulator()
        counter = Counter.deploy(chain)
        with chain.snapshot_scope():
            counter.increment()
            self.assertEqual(counter.read_round(), 1)
        self.assertEqual(counter.read_round(), 0)
```

## Go

- **Module:** `github.com/salamaashoush/moonproof-go`
- **Scaffold:** `moonproof init my-app --language go`

```go
package main

import (
    "testing"
    moonproof "github.com/salamaashoush/moonproof-go"
)

func TestCounter(t *testing.T) {
    chain, err := moonproof.ChainFromEnvSync()
    if err != nil {
        t.Fatal(err)
    }
    defer chain.Destroy()

    counter, err := chain.DeployContract("counter")
    if err != nil {
        t.Fatal(err)
    }
    bob, _ := counter.AsAccount("bob")
    if _, err := bob.CallSync("increment", nil); err != nil {
        t.Fatal(err)
    }
    got, _ := counter.ReadInt("round")
    if got != 1 {
        t.Fatalf("round = %d, want 1", got)
    }
}
```

## Kotlin

- **Artifact:** `io.github.salamaashoush:moonproof` on Maven Central (single multi-platform JAR)
- **Scaffold:** `moonproof init my-app --language kotlin`

```kotlin
import io.moonproof.chainFromEnv
import io.moonproof.simulator
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlinx.coroutines.runBlocking

class CounterTest {
    @Test
    fun incrementAndSnapshot() = runBlocking {
        simulator().use { chain ->
            val counter = chain.deploy("counter")
            chain.withSnapshot {
                counter.asAccount("bob").call("increment")
                assertEquals(1L, counter.readLong("round"))
            }
            assertEquals(0L, counter.readLong("round"))
        }
    }
}
```

## Swift

- **SwiftPM package:** `https://github.com/salamaashoush/moonproof-swift.git` (bundles macOS XCFramework)
- **Scaffold:** `moonproof init my-app --language swift`

```swift
import XCTest
import Moonproof

final class CounterTests: XCTestCase {
    func testIncrementAndSnapshot() async throws {
        let chain = try simulator()
        let counter = try await chain.deploy("counter")
        try await chain.withSnapshot {
            _ = try await counter.asAccount(name: "bob").call("increment")
            XCTAssertEqual(try await counter.readInt64("round"), 1)
        }
        XCTAssertEqual(try await counter.readInt64("round"), 0)
    }
}
```

## C#

- **NuGet package:** `Moonproof` (RID-packed native libraries)
- **Scaffold:** `moonproof init my-app --language csharp`

```csharp
using System.Threading.Tasks;
using Moonproof;
using Xunit;

public class CounterTest {
    [Fact]
    public async Task IncrementAndSnapshot() {
        using var chain = MoonproofSdk.Simulator();
        using var counter = await chain.Deploy("counter");
        await chain.WithSnapshotAsync(async () => {
            using var bob = counter.AsAccount("bob");
            await bob.CallAsync("increment");
            Assert.Equal(1L, await counter.ReadInt64Async("round"));
        });
        Assert.Equal(0L, await counter.ReadInt64Async("round"));
    }
}
```

## Ruby

- **Gem:** `moonproof` on RubyGems (platform gems)
- **Scaffold:** `moonproof init my-app --language ruby`

```ruby
require "minitest/autorun"
require "moonproof"
require "counter"

class CounterTest < Minitest::Test
  def test_increment_and_snapshot
    chain = Moonproof.simulator
    counter = Counter.deploy(chain)
    chain.with_snapshot do
      counter.as_account("bob").increment
      assert_equal 1, counter.read_round
    end
    assert_equal 0, counter.read_round
  end
end
```

## Developing against a local Moonproof checkout

To build and test against unreleased local FFI bindings from a Moonproof checkout:

```bash
scripts/generate-ffi-packages.sh
```

Then set `MOONPROOF_FFI_PACKAGES=/path/to/moonproof/bindings/ffi` (Kotlin, Swift, C#, Ruby), `pip install /path/to/moonproof/bindings/ffi/python` (Python), or add a `replace` directive in `go.mod` (Go).
