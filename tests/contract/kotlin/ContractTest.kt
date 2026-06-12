// Kotlin harness for the cross-binding contract test suite.
//
// Loads `tests/contract/scenarios.json` and runs every scenario
// against the Kotlin binding, asserting the expected output. Mirrors
// the harness in every other host language under
// `tests/contract/<lang>/`.
//
// Per RFC 0001 §"Cross-binding contract tests": adding a scenario in
// `scenarios.json` adds it to every host-language harness automatically.

package moonproof.contract

import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import uniffi.moonproof.*
import java.util.Base64
import kotlin.system.exitProcess

private var failures = 0

private fun pass(name: String) {
    println("ok    $name")
}

private fun fail(name: String, detail: String) {
    println("FAIL  $name — $detail")
    failures += 1
}

private fun b64(s: String): ByteArray = Base64.getDecoder().decode(s)

private class Reverser : SigningProvider {
    override fun sign(payload: SecretBytes): ByteArray = payload.expose().reversedArray()
}

private fun counterIrFixturePath(): String =
    System.getenv("MOONPROOF_COUNTER_IR_FIXTURE")
        ?: "crates/runtime-ir/tests/fixtures/counter.cbor"


private class NoWitnesses : Witnesses {
    override fun invoke(
        witnessName: String,
        args: RuntimeValue,
        privateState: RuntimeValue,
    ): WitnessInvocation = throw IllegalStateException("counter has no witnesses: $witnessName")
}

private fun generatedCounterRound(increment: Boolean): java.math.BigInteger = runBlocking {
    val contract = app.contracts.counter.Counter(NoWitnesses())
    val init = contract.initialState(
        app.contracts.counter.ConstructorContext(
            initialPrivateState = RuntimeValue.Null,
            coinPublicKeyBytes = ByteArray(32) { 1 },
        )
    )
    var state = init.initialContractStateBytes
    if (increment) {
        val res = contract.circuits.increment(
            app.contracts.counter.CircuitContext(
                contractAddressBytes = ByteArray(32) { 7 },
                contractStateBytes = state,
                privateState = init.initialPrivateState,
                coinPublicKeyBytes = ByteArray(32) { 1 },
                currentTimeSecs = 0L,
            )
        )
        state = res.context.contractStateBytes
    }
    contract.ledger(state).round
}

private fun runScenario(scenario: JSONObject) {
    val name = scenario.getString("name")
    val call = scenario.getString("call")
    try {
        when (call) {
            "moonproof_version" -> {
                val v = moonproofVersion()
                if (v.isNotEmpty()) pass(name)
                else fail(name, "got empty string")
            }
            "proof_versions" -> {
                val expected = scenario.getString("expect_contains")
                if (proofVersions().contains(expected)) pass(name)
                else fail(name, "expected $expected in ${proofVersions()}")
            }
            "secret_bytes_round_trip" -> {
                val plaintext = b64(scenario.getJSONObject("args").getString("plaintext_b64"))
                val sb = SecretBytes.fromPlaintext(plaintext)
                val expected = b64(scenario.getString("expect_b64"))
                if (sb.expose().contentEquals(expected)) pass(name)
                else fail(name, "round-trip mismatch")
            }
            "secret_bytes_len" -> {
                val plaintext = b64(scenario.getJSONObject("args").getString("plaintext_b64"))
                val sb = SecretBytes.fromPlaintext(plaintext)
                val expectedInt = scenario.getInt("expect_int").toUInt()
                if (sb.len() == expectedInt) pass(name)
                else fail(name, "len ${sb.len()} != expected $expectedInt")
            }
            "circuit_k_throws" -> {
                val prover = Prover()
                val zkir = scenario.getJSONObject("args").getString("zkir_json")
                var caught = false
                try {
                    prover.circuitK(zkir)
                } catch (e: ProverException) {
                    val expected = scenario.getString("expect_error")
                    val variantName = e::class.simpleName ?: ""
                    if (variantName == expected) {
                        caught = true
                    } else {
                        fail(name, "expected $expected, got $variantName")
                        return
                    }
                }
                if (caught) pass(name) else fail(name, "no exception thrown")
            }
            "sign_payloads_with_reverser" -> {
                val payloads = scenario.getJSONObject("args").getJSONArray("payloads_b64").let {
                    (0 until it.length()).map { i -> b64(it.getString(i)) }
                }
                val expected = scenario.getJSONArray("expect_b64_list").let {
                    (0 until it.length()).map { i -> b64(it.getString(i)) }
                }
                runBlocking {
                    val sigs = signPayloads(Reverser(), payloads)
                    val ok = sigs.size == expected.size &&
                        sigs.zip(expected).all { (a, b) -> a.contentEquals(b) }
                    if (ok) pass(name) else fail(name, "signature mismatch")
                }
            }
            "runtime_ir_handle_parses_counter_fixture" -> {
                RuntimeIrHandle.fromPath(counterIrFixturePath())
                pass(name)
            }
            "runtime_ir_handle_compiler_version_starts_with" -> {
                val expected = scenario.getJSONObject("args").getString("expected_prefix")
                val ir = RuntimeIrHandle.fromPath(counterIrFixturePath())
                val cv = ir.contractMetadata().compilerVersion
                if (cv.startsWith(expected)) pass(name)
                else fail(name, "compiler_version $cv does not start with $expected")
            }
            "runtime_ir_handle_has_at_least_one_circuit" -> {
                val ir = RuntimeIrHandle.fromPath(counterIrFixturePath())
                if (ir.contractMetadata().circuitCount >= 1u) pass(name)
                else fail(name, "circuit_count = ${ir.contractMetadata().circuitCount}")
            }
            "runtime_ir_handle_circuit_signature_includes" -> {
                val expected = scenario.getJSONObject("args").getString("expected_circuit_name")
                val ir = RuntimeIrHandle.fromPath(counterIrFixturePath())
                val names = ir.circuitSignatures().map { it.name }
                if (names.contains(expected)) pass(name)
                else fail(name, "circuit $expected not in $names")
            }
            "generated_counter_initial_round" -> {
                val round = generatedCounterRound(increment = false)
                val expected = scenario.getInt("expect_int").toBigInteger()
                if (round == expected) pass(name)
                else fail(name, "round $round != $expected")
            }
            "generated_counter_increment_round" -> {
                val round = generatedCounterRound(increment = true)
                val expected = scenario.getInt("expect_int").toBigInteger()
                if (round == expected) pass(name)
                else fail(name, "round $round != $expected")
            }
            else -> fail(name, "unknown call: $call")
        }
    } catch (e: Throwable) {
        fail(name, "uncaught: $e")
    }
}

fun main(args: Array<String>) {
    val scenariosPath = args.getOrElse(0) { "tests/contract/scenarios.json" }
    val text = java.io.File(scenariosPath).readText()
    val spec = JSONObject(text)
    val scenarios = spec.getJSONArray("scenarios")
    for (i in 0 until scenarios.length()) {
        runScenario(scenarios.getJSONObject(i))
    }

    println()
    if (failures == 0) {
        println("ALL CONTRACT SCENARIOS PASSED")
        exitProcess(0)
    } else {
        println("$failures CONTRACT SCENARIO(S) FAILED")
        exitProcess(1)
    }
}
