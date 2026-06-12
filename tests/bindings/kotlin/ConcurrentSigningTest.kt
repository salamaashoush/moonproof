// Nonce-reuse regression test: concurrent_signing_does_not_reuse_nonces.
//
// Schnorr nonce-reuse defense: `Send + Sync` on the FFI signer is load-bearing.
// requires every binding's contract-test harness to drive 1000 parallel
// `sign(...)` calls and assert no signature pair shares a nonce.
//
// We model a deliberately fragile host signer that derives each call's
// "nonce" from a counter incremented WITHOUT a lock. The FFI boundary's
// serialize-by-default semantics protect it; if a future change ever
// regresses that, this test sees nonces collide and fails.

package moonproof.tests

import kotlinx.coroutines.runBlocking
import uniffi.moonproof.*
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.system.exitProcess

private class NonceLeakingSigner : SigningProvider {
    // Deliberately NOT `@Volatile` — the protection is supposed to live
    // at the FFI layer, not in the host implementation.
    var counter: Int = 0

    override fun sign(payload: SecretBytes): ByteArray {
        val nonce = counter
        // Tiny busy-loop window so a parallel caller has a real
        // chance to clobber `counter` before our increment runs.
        repeat(50) { /* spin */ }
        counter = nonce + 1

        // Emit `[u64 nonce big-endian][payload]` so the assertion
        // logic can extract just the nonce prefix.
        val plain = payload.expose()
        val out = ByteBuffer.allocate(8 + plain.size).order(ByteOrder.BIG_ENDIAN)
        out.putLong(nonce.toLong())
        out.put(plain)
        return out.array()
    }
}

fun main() {
    val signer = NonceLeakingSigner()
    val payloads = (0 until 1000).map { "intent-${"%04d".format(it)}".toByteArray() }

    val signatures = runBlocking { signPayloads(signer, payloads) }

    val nonces = signatures.map { sig ->
        ByteBuffer.wrap(sig.copyOfRange(0, 8)).order(ByteOrder.BIG_ENDIAN).long
    }
    val unique = nonces.toSet()
    val duplicates = nonces.size - unique.size

    if (duplicates == 0) {
        println("ok    concurrent_signing_does_not_reuse_nonces — 1000 unique nonces")
        if (signer.counter != 1000) {
            println("WARN  counter ended at ${signer.counter}, expected 1000")
        }
        exitProcess(0)
    } else {
        println("FAIL  $duplicates of ${nonces.size} signatures shared a nonce")
        println("FAIL  FFI Send+Sync serialization regressed (Schnorr nonce-reuse defense).")
        exitProcess(1)
    }
}
