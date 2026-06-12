// Swift harness for the cross-binding contract test suite.
//
// Loads `tests/contract/scenarios.json` and runs every scenario
// against the Swift binding, asserting the expected output.
//
// Per RFC 0001 §"Cross-binding contract tests": adding a scenario in
// `scenarios.json` adds it to every host-language harness automatically.

import Foundation
import moonproof

var failures = 0

func pass(_ name: String) {
    print("ok    \(name)")
}

func fail(_ name: String, _ detail: String) {
    print("FAIL  \(name) — \(detail)")
    failures += 1
}

func b64(_ s: String) -> Data {
    return Data(base64Encoded: s) ?? Data()
}

final class Reverser: SigningProvider, @unchecked Sendable {
    func sign(payload: SecretBytes) throws -> Data {
        return Data(payload.expose().reversed())
    }
}

func counterIrFixturePath() -> String {
    if let env = ProcessInfo.processInfo.environment["MOONPROOF_COUNTER_IR_FIXTURE"], !env.isEmpty {
        return env
    }
    return "crates/runtime-ir/tests/fixtures/counter.cbor"
}


final class NoWitnesses: Witnesses {
    func invoke(witnessName: String, args: RuntimeValue, privateState: RuntimeValue) throws -> WitnessInvocation {
        fatalError("counter has no witnesses: \(witnessName)")
    }
}

func generatedCounterRound(increment: Bool) async throws -> UInt128 {
    let contract = try Counter(witnesses: NoWitnesses())
    let initRes = try await contract.initialState(ctx: ConstructorContext(
        initialPrivateState: RuntimeValue.null,
        coinPublicKeyBytes: Data(repeating: 1, count: 32)
    ))
    var state = initRes.initialContractStateBytes
    if increment {
        let res = try await contract.circuits.increment(ctx: CircuitContext(
            contractAddressBytes: Data(repeating: 7, count: 32),
            contractStateBytes: state,
            privateState: initRes.initialPrivateState,
            coinPublicKeyBytes: Data(repeating: 1, count: 32),
            currentTimeSecs: 0
        ))
        state = res.context.contractStateBytes
    }
    return try contract.ledger(state).round
}

func runScenario(_ scenario: [String: Any]) async {
    guard let name = scenario["name"] as? String,
          let call = scenario["call"] as? String else {
        return
    }

    do {
        switch call {
        case "moonproof_version":
            let v = moonproofVersion()
            v.isEmpty ? fail(name, "got empty string") : pass(name)

        case "proof_versions":
            let want = scenario["expect_contains"] as? String ?? ""
            proofVersions().contains(want) ? pass(name) : fail(name, "no \(want) in \(proofVersions())")

        case "secret_bytes_round_trip":
            let args = scenario["args"] as! [String: Any]
            let plaintext = b64(args["plaintext_b64"] as! String)
            let sb = SecretBytes.fromPlaintext(plaintext: plaintext)
            let want = b64(scenario["expect_b64"] as! String)
            sb.expose() == want ? pass(name) : fail(name, "round-trip mismatch")

        case "secret_bytes_len":
            let args = scenario["args"] as! [String: Any]
            let plaintext = b64(args["plaintext_b64"] as! String)
            let sb = SecretBytes.fromPlaintext(plaintext: plaintext)
            let want = UInt32(scenario["expect_int"] as! Int)
            sb.len() == want ? pass(name) : fail(name, "len \(sb.len()) != \(want)")

        case "circuit_k_throws":
            let prover = try Prover()
            let zkir = (scenario["args"] as! [String: Any])["zkir_json"] as! String
            let expected = scenario["expect_error"] as! String
            do {
                _ = try prover.circuitK(zkirJson: zkir)
                fail(name, "no exception thrown")
            } catch let ProverError.ZkirParse where expected == "ZkirParse" {
                pass(name)
            } catch let ProverError.Proving where expected == "Proving" {
                pass(name)
            } catch let ProverError.Verification where expected == "Verification" {
                pass(name)
            } catch let ProverError.SrsLoad where expected == "SrsLoad" {
                pass(name)
            } catch let ProverError.InvalidWitness where expected == "InvalidWitness" {
                pass(name)
            } catch let ProverError.Deserialization where expected == "Deserialization" {
                pass(name)
            } catch let ProverError.Io where expected == "Io" {
                pass(name)
            } catch let ProverError.Serialization where expected == "Serialization" {
                pass(name)
            } catch let ProverError.Internal where expected == "Internal" {
                pass(name)
            } catch {
                fail(name, "wrong error: \(error)")
            }

        case "sign_payloads_with_reverser":
            let args = scenario["args"] as! [String: Any]
            let payloadStrs = args["payloads_b64"] as! [String]
            let expectedStrs = scenario["expect_b64_list"] as! [String]
            let payloads = payloadStrs.map { b64($0) }
            let expected = expectedStrs.map { b64($0) }
            let sigs = try await signPayloads(provider: Reverser(), payloads: payloads)
            let ok = sigs.count == expected.count && zip(sigs, expected).allSatisfy { $0 == $1 }
            ok ? pass(name) : fail(name, "signatures mismatch")

        case "runtime_ir_handle_parses_counter_fixture":
            _ = try RuntimeIrHandle.fromPath(path: counterIrFixturePath())
            pass(name)

        case "runtime_ir_handle_compiler_version_starts_with":
            let want = (scenario["args"] as! [String: Any])["expected_prefix"] as! String
            let ir = try RuntimeIrHandle.fromPath(path: counterIrFixturePath())
            let cv = ir.contractMetadata().compilerVersion
            cv.hasPrefix(want)
                ? pass(name)
                : fail(name, "compiler_version \(cv) does not start with \(want)")

        case "runtime_ir_handle_has_at_least_one_circuit":
            let ir = try RuntimeIrHandle.fromPath(path: counterIrFixturePath())
            ir.contractMetadata().circuitCount >= 1
                ? pass(name)
                : fail(name, "circuit_count = \(ir.contractMetadata().circuitCount)")

        case "runtime_ir_handle_circuit_signature_includes":
            let want = (scenario["args"] as! [String: Any])["expected_circuit_name"] as! String
            let ir = try RuntimeIrHandle.fromPath(path: counterIrFixturePath())
            let names = try ir.circuitSignatures().map { $0.name }
            names.contains(want)
                ? pass(name)
                : fail(name, "circuit \(want) not in \(names)")

        case "generated_counter_initial_round":
            let round = try await generatedCounterRound(increment: false)
            let expected = UInt128(scenario["expect_int"] as! Int)
            round == expected ? pass(name) : fail(name, "round \(round) != \(expected)")

        case "generated_counter_increment_round":
            let round = try await generatedCounterRound(increment: true)
            let expected = UInt128(scenario["expect_int"] as! Int)
            round == expected ? pass(name) : fail(name, "round \(round) != \(expected)")

        default:
            fail(name, "unknown call: \(call)")
        }
    } catch {
        fail(name, "uncaught: \(error)")
    }
}

@main
struct ContractMain {
    static func main() async {
        let path = CommandLine.arguments.count > 1
            ? CommandLine.arguments[1]
            : "tests/contract/scenarios.json"
        let url = URL(fileURLWithPath: path)
        guard let data = try? Data(contentsOf: url),
              let spec = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let scenarios = spec["scenarios"] as? [[String: Any]] else {
            print("FAIL  could not load scenarios at \(path)")
            exit(2)
        }

        for scenario in scenarios {
            await runScenario(scenario)
        }

        print()
        if failures == 0 {
            print("ALL CONTRACT SCENARIOS PASSED")
            exit(0)
        } else {
            print("\(failures) CONTRACT SCENARIO(S) FAILED")
            exit(1)
        }
    }
}
