// Nonce-reuse regression test: concurrent_signing_does_not_reuse_nonces.
//
// Schnorr nonce-reuse defense: `Send + Sync` on the FFI signer is load-bearing.
// requires every binding's contract-test harness to drive 1000 parallel
// `sign(...)` calls and assert no signature pair shares a nonce.

import Foundation
import moonproof

/// Models a Schnorr-style host signer whose nonce derivation is NOT
/// internally synchronized. We emit `[u64 nonce big-endian][payload]`;
/// the test detects nonce collisions by inspecting just the prefix.
final class NonceLeakingSigner: SigningProvider, @unchecked Sendable {
    var counter: UInt64 = 0

    func sign(payload: SecretBytes) throws -> Data {
        let nonce = counter
        // Tiny busy window so parallel callers have a chance to
        // interleave under a (hypothetical) regression.
        for _ in 0..<50 { /* spin */ }
        counter = nonce + 1

        var prefix = nonce.bigEndian
        var out = Data(bytes: &prefix, count: 8)
        out.append(payload.expose())
        return out
    }
}

let semaphore = DispatchSemaphore(value: 0)
var failures = 0

Task {
    let signer = NonceLeakingSigner()
    let payloads: [Data] = (0..<1000).map { i in
        Data(String(format: "intent-%04d", i).utf8)
    }

    do {
        let sigs = try await signPayloads(provider: signer, payloads: payloads)
        guard sigs.count == 1000 else {
            print("FAIL  got \(sigs.count) sigs, want 1000")
            failures += 1
            semaphore.signal()
            return
        }

        var seen = Set<UInt64>()
        var duplicates = 0
        for sig in sigs {
            let nonce = sig.subdata(in: 0..<8).withUnsafeBytes { $0.load(as: UInt64.self).bigEndian }
            if !seen.insert(nonce).inserted {
                duplicates += 1
            }
        }

        if duplicates == 0 {
            print("ok    concurrent_signing_does_not_reuse_nonces — 1000 unique nonces")
        } else {
            print("FAIL  \(duplicates) of 1000 signatures shared a nonce")
            failures += 1
        }

        if signer.counter != 1000 {
            print("WARN  counter ended at \(signer.counter), want 1000")
        }
    } catch {
        print("FAIL  signPayloads threw: \(error)")
        failures += 1
    }

    semaphore.signal()
}
semaphore.wait()
exit(failures == 0 ? 0 : 1)
