// Smoke test for the Moonproof Swift binding.
//
// Mirrors `tests/bindings/python/test_smoke.py` and the Kotlin test —
// every UDL surface exercised once, plus the SigningProvider callback.
// Run via `tests/bindings/swift/run.sh`.
//
// Hand-rolled assertions instead of XCTest so we don't need an Xcode
// project layout — the test compiles to a flat executable.

import Foundation
import moonproof

var failures = 0

func check(_ name: String, _ ok: Bool, _ detail: String = "") {
    if ok {
        print("ok    \(name)")
    } else {
        print("FAIL  \(name)\(detail.isEmpty ? "" : " — \(detail)")")
        failures += 1
    }
}

// ---------------------------------------------------------------------------
// Namespace functions
// ---------------------------------------------------------------------------

let v = moonproofVersion()
check("moonproofVersion non-empty", !v.isEmpty, "got: '\(v)'")
check("moonproofVersion contains digit", v.contains(where: { $0.isNumber }), "got: '\(v)'")
check("proofVersions contains V2", proofVersions().contains("V2"))

// ---------------------------------------------------------------------------
// SecretBytes
// ---------------------------------------------------------------------------

let helloBytes = Data("hello secret".utf8)
let sb = SecretBytes.fromPlaintext(plaintext: helloBytes)
check("SecretBytes.len", sb.len() == 12)
check("SecretBytes.isEmpty=false", !sb.isEmpty())
check("SecretBytes.expose", sb.expose() == helloBytes)

let empty = SecretBytes.fromPlaintext(plaintext: Data())
check("empty SecretBytes.len", empty.len() == 0)
check("empty SecretBytes.isEmpty=true", empty.isEmpty())

// ---------------------------------------------------------------------------
// Prover — error surface
// ---------------------------------------------------------------------------

let prover = try Prover()
do {
    _ = try prover.circuitK(zkirJson: "not valid json")
    check("circuitK rejects garbage", false, "expected throw")
} catch let ProverError.ZkirParse(details: details) {
    check("circuitK throws ZkirParse with details", !details.isEmpty)
} catch {
    check("circuitK throws ZkirParse", false, "wrong error type: \(error)")
}

// ---------------------------------------------------------------------------
// SigningProvider callback
// ---------------------------------------------------------------------------

final class CountingProvider: SigningProvider, @unchecked Sendable {
    private let lock = NSLock()
    private(set) var calls = 0

    func sign(payload: SecretBytes) throws -> Data {
        lock.lock()
        calls += 1
        lock.unlock()
        return Data(payload.expose().reversed())
    }
}

final class RefusingProvider: SigningProvider, @unchecked Sendable {
    func sign(payload: SecretBytes) throws -> Data {
        throw SigningError.Refused(details: "user said no")
    }
}

let semaphore = DispatchSemaphore(value: 0)
var asyncOK = false
var asyncDetail = ""
var refusalCaught = false

Task {
    let provider = CountingProvider()
    let payloads: [Data] = [Data("alpha".utf8), Data("bravo".utf8), Data("charlie".utf8)]
    do {
        let signatures = try await signPayloads(provider: provider, payloads: payloads)
        asyncOK =
            signatures.count == 3
            && String(decoding: signatures[0], as: UTF8.self) == "ahpla"
            && String(decoding: signatures[1], as: UTF8.self) == "ovarb"
            && String(decoding: signatures[2], as: UTF8.self) == "eilrahc"
            && provider.calls == 3
        asyncDetail = "got \(signatures.count) sigs, \(provider.calls) calls"
    } catch {
        asyncDetail = "unexpected error: \(error)"
    }

    do {
        _ = try await signPayloads(provider: RefusingProvider(), payloads: [Data("x".utf8)])
    } catch SigningError.Refused {
        refusalCaught = true
    } catch {
        asyncDetail += " | refusal got wrong error: \(error)"
    }

    semaphore.signal()
}
semaphore.wait()

check("signPayloads happy path", asyncOK, asyncDetail)
check("RefusingProvider raises SigningError.Refused", refusalCaught)

// ---------------------------------------------------------------------------
// Exit code
// ---------------------------------------------------------------------------

print()
if failures == 0 {
    print("ALL TESTS PASSED")
    exit(0)
} else {
    print("\(failures) TEST(S) FAILED")
    exit(1)
}
