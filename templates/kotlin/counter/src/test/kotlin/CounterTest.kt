// Simulator and network tests for the counter contract.
//
// Run via `moonproof test` (or `moonproof test --coverage` for circuit coverage).
// Switch chains without editing tests via `moonproof test --chain localdev --wallet dev`.

import io.moonproof.chainFromEnv
import io.moonproof.simulator
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlinx.coroutines.runBlocking

class CounterTest {
    @Test
    fun startsAtZero() = runBlocking {
        chainFromEnv().use { chain ->
            chain.deploy("counter").use { counter ->
                assertEquals(0L, counter.readLong("round"))
            }
        }
    }

    @Test
    fun incrementAdvancesRound() = runBlocking {
        chainFromEnv().use { chain ->
            chain.deploy("counter").use { counter ->
                counter.call("increment")
                counter.call("increment")
                assertEquals(2L, counter.readLong("round"))
            }
        }
    }

    @Test
    fun anyoneMayIncrement() = runBlocking {
        chainFromEnv().use { chain ->
            chain.deploy("counter").use { counter ->
                counter.asAccount("bob").use { bob ->
                    bob.call("increment")
                }
                assertEquals(1L, counter.readLong("round"))
            }
        }
    }

    @Test
    fun snapshotAndRevert() = runBlocking {
        simulator().use { chain ->
            chain.deploy("counter").use { counter ->
                chain.withSnapshot {
                    counter.call("increment")
                    assertEquals(1L, counter.readLong("round"))
                }
                assertEquals(0L, counter.readLong("round"))
            }
        }
    }
}
