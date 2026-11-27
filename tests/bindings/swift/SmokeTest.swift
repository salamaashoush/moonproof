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
// Built-in providers — constructor reachability + error surfaces.
// ---------------------------------------------------------------------------

let zeroWallet = WalletProvider.statelessZeroKeys()
let zeroCpk = zeroWallet.coinPublicKey()
let zeroEpk = zeroWallet.encryptionPublicKey()
check("WalletProvider.statelessZeroKeys coin pk all-zero", zeroCpk.bytes == Data(repeating: 0, count: 32))
check("WalletProvider.statelessZeroKeys enc pk all-zero", zeroEpk.bytes == Data(repeating: 0, count: 32))

let cpkBytes = Data(repeating: 0xAB, count: 32)
let epkBytes = Data(repeating: 0xCD, count: 32)
do {
    let provider = try WalletProvider.stateless(
        coinPublicKey: CoinPublicKey(bytes: cpkBytes),
        encryptionPublicKey: EncPublicKey(bytes: epkBytes)
    )
    check("FacadeWalletProvider preserves coin pk", provider.coinPublicKey().bytes == cpkBytes)
    check("FacadeWalletProvider preserves enc pk", provider.encryptionPublicKey().bytes == epkBytes)
} catch {
    check("FacadeWalletProvider 32-byte construction succeeds", false, "got error: \(error)")
}

do {
    _ = try WalletProvider.stateless(
        coinPublicKey: CoinPublicKey(bytes: Data([0x00, 0x01, 0x02, 0x03])),
        encryptionPublicKey: EncPublicKey(bytes: Data(repeating: 0, count: 32))
    )
    check("FacadeWalletProvider rejects 4-byte coin pk", false, "expected throw")
} catch is ContractRuntimeError {
    check("FacadeWalletProvider rejects 4-byte coin pk via ContractRuntimeError", true)
} catch {
    check("FacadeWalletProvider rejects 4-byte coin pk", false, "wrong type: \(error)")
}

let fsZk = ZkConfigProvider.filesystem(root: "/tmp/moonproof-test-fixture")
check(
    "ZkConfigProvider.filesystem round-trips root",
    fsZk.root() == "/tmp/moonproof-test-fixture"
)

_ = PrivateStateProvider.inMemory()
check("PrivateStateProvider.inMemory() succeeds", true)

do {
    _ = try PublicDataProvider.indexer(baseUrl: "http://127.0.0.1:65535")
    check("PublicDataProvider.indexer() succeeds", true)
} catch {
    check("PublicDataProvider.indexer() succeeds", false, "got: \(error)")
}

do {
    _ = try PublicDataProvider.indexer(baseUrl: "not a url")
    check("IndexerPublicDataProvider rejects garbage URL", false, "expected throw")
} catch is IndexerError {
    check("IndexerPublicDataProvider rejects garbage URL via IndexerError", true)
} catch {
    check("IndexerPublicDataProvider rejects garbage URL", false, "wrong type: \(error)")
}

let builderSemaphore = DispatchSemaphore(value: 0)
var builderCaught = false
var builderDetail = ""
Task {
    let builder = ContractProvidersBuilder()
    do {
        _ = try await builder.build()
    } catch let error as BuildError {
        builderCaught = true
        switch error {
        case .MissingSlot(let slot):
            if slot != "private_state" {
                builderDetail = "wrong slot: \(slot)"
            }
        default:
            builderDetail = "wrong variant: \(error)"
        }
    } catch {
        builderDetail = "wrong type: \(error)"
    }
    builderSemaphore.signal()
}
builderSemaphore.wait()
check("Empty builder.build() raises BuildError.MissingSlot", builderCaught, builderDetail)

// ---------------------------------------------------------------------------
// Unified testkit simulator API
// ---------------------------------------------------------------------------

let testkitSem = DispatchSemaphore(value: 0)
Task {
    do {
        let fixture = ProcessInfo.processInfo.environment["MOONPROOF_COUNTER_IR_FIXTURE"]
            ?? "crates/runtime-ir/tests/fixtures/counter.cbor"
        let ir = try Data(contentsOf: URL(fileURLWithPath: fixture))
        let artifact = try artifactFromBytes(name: "counter", runtimeIr: ir, verifierKeys: [:])
        check("testkit artifact.name", artifact.name() == "counter")
        check("testkit NIGHT", NIGHT == String(repeating: "0", count: 64))

        let chain = try simulator()
        check("testkit chain.kind", chain.kind() == "simulator")

        let counter = try await chain.deploy(artifact)
        check("testkit initial round == 0", try await counter.readInt64("round") == 0)

        let receipt = try await counter.tx("increment")
        check("testkit receipt txHash nil", receipt.txHash() == nil)
        check("testkit round == 1", try await counter.readInt64("round") == 1)

        try await chain.withSnapshot {
            let bob = try counter.asAccount(name: "bob")
            _ = try await bob.call("increment")
            check("testkit bob round == 2", try await counter.readInt64("round") == 2)
        }
        check("testkit revert round == 1", try await counter.readInt64("round") == 1)

        _ = try await chain.batch { batchId in
            _ = try await counter.callInBatch(batchId: batchId, circuit: "increment", args: [])
        }
        check("testkit batch round == 2", try await counter.readInt64("round") == 2)

        let alice = try chain.holderForAccount(name: "alice")
        try await chain.fund(holder: alice, amount: "500", token: nil)
        check("testkit alice balance == 500", try await chain.balance(holder: alice, token: nil) == "500")

        let t0 = try await chain.now()
        try await chain.advance(seconds: 60)
        check("testkit clock advanced", try await chain.now() == t0 + 60)

        let phrase = try generateMnemonic(words: 24)
        check("keystore validateMnemonic", validateMnemonic(phrase: phrase))
    } catch {
        check("testkit simulator lifecycle", false, "threw: \(error)")
    }
    testkitSem.signal()
}
testkitSem.wait()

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
