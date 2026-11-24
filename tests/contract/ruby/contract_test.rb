# Ruby harness for the cross-binding contract test suite.
#
# Loads `tests/contract/scenarios.json` and runs every scenario against
# the Ruby binding, asserting the expected output. Mirrors the harness
# in every other host language under `tests/contract/<lang>/`.
#
# Scenarios requiring foreign-implemented callbacks (SigningProvider)
# are reported as SKIP: the UniFFI Ruby bindgen cannot implement
# foreign traits yet (mozilla/uniffi-rs#3010); Ruby hosts use the
# Rust-side implementations (e.g. `Moonproof.rejecting_witnesses`).

require "json"
require "base64"

REPO_ROOT = File.expand_path("../../..", __dir__)
$LOAD_PATH.unshift File.join(REPO_ROOT, "bindings", "ffi", "ruby", "lib")
require_relative File.join(REPO_ROOT, "bindings", "ffi", "ruby", "lib", "moonproof")
require_relative File.join(REPO_ROOT, "target", "generated-facades", "ruby", "counter")

COUNTER_IR_FIXTURE = File.join(REPO_ROOT, "crates", "runtime-ir", "tests", "fixtures", "counter.cbor")

$failures = 0

def pass(name) = puts("ok    #{name}")
def skip(name, why) = puts("skip  #{name} — #{why}")

def fail(name, detail)
  puts "FAIL  #{name} — #{detail}"
  $failures += 1
end

def b64(s) = Base64.decode64(s)

def generated_counter_round(increment:)
  contract = Counter::Contract.new(Moonproof.rejecting_witnesses)
  init = contract.initial_state(Counter::ConstructorContext.new(
    initial_private_state: nil,
    coin_public_key_bytes: ([1] * 32).pack("C*"),
    signing_key_bytes: nil,
  ))
  state = init.initial_contract_state_bytes
  if increment
    res = contract.circuits.increment(Counter::CircuitContext.new(
      contract_address_bytes: ([7] * 32).pack("C*"),
      contract_state_bytes: state,
      private_state: init.initial_private_state,
      coin_public_key_bytes: ([1] * 32).pack("C*"),
      current_time_secs: 0,
    ))
    state = res.context.contract_state_bytes
  end
  contract.ledger(state).round
end

def run_scenario(scenario)
  name = scenario["name"]
  call = scenario["call"]
  case call
  when "moonproof_version"
    v = Moonproof.moonproof_version
    v.empty? ? fail(name, "empty version") : pass(name)
  when "proof_versions"
    expected = scenario["expect_contains"]
    Moonproof.proof_versions.include?(expected) ? pass(name) : fail(name, "#{expected} missing")
  when "secret_bytes_round_trip"
    sb = Moonproof::SecretBytes.from_plaintext(b64(scenario["args"]["plaintext_b64"]))
    sb.expose == b64(scenario["expect_b64"]) ? pass(name) : fail(name, "round-trip mismatch")
  when "secret_bytes_len"
    sb = Moonproof::SecretBytes.from_plaintext(b64(scenario["args"]["plaintext_b64"]))
    sb.len == scenario["expect_int"] ? pass(name) : fail(name, "len #{sb.len}")
  when "circuit_k_throws"
    prover = Moonproof::Prover.new
    begin
      prover.circuit_k(scenario["args"]["zkir_json"])
      fail(name, "no exception thrown")
    rescue StandardError => e
      # Error variants are classes inside the Moonproof::ProverError module.
      variant = e.class.name.split("::").last
      variant == scenario["expect_error"] ? pass(name) : fail(name, "expected #{scenario["expect_error"]}, got #{variant}")
    end
  when "sign_payloads_with_reverser"
    skip(name, "foreign callback traits unsupported by UniFFI Ruby bindgen (uniffi-rs#3010)")
  when "runtime_ir_handle_parses_counter_fixture"
    Moonproof::RuntimeIrHandle.from_path(COUNTER_IR_FIXTURE)
    pass(name)
  when "runtime_ir_handle_compiler_version_starts_with"
    cv = Moonproof::RuntimeIrHandle.from_path(COUNTER_IR_FIXTURE).contract_metadata.compiler_version
    cv.start_with?(scenario["args"]["expected_prefix"]) ? pass(name) : fail(name, "compiler_version #{cv}")
  when "runtime_ir_handle_has_at_least_one_circuit"
    count = Moonproof::RuntimeIrHandle.from_path(COUNTER_IR_FIXTURE).contract_metadata.circuit_count
    count >= 1 ? pass(name) : fail(name, "circuit_count = #{count}")
  when "runtime_ir_handle_circuit_signature_includes"
    names = Moonproof::RuntimeIrHandle.from_path(COUNTER_IR_FIXTURE).circuit_signatures.map(&:name)
    want = scenario["args"]["expected_circuit_name"]
    names.include?(want) ? pass(name) : fail(name, "circuit #{want} not in #{names}")
  when "generated_counter_initial_round"
    round = generated_counter_round(increment: false)
    round == scenario["expect_int"] ? pass(name) : fail(name, "round #{round}")
  when "generated_counter_increment_round"
    round = generated_counter_round(increment: true)
    round == scenario["expect_int"] ? pass(name) : fail(name, "round #{round}")
  else
    fail(name, "unknown call: #{call}")
  end
rescue StandardError => e
  fail(name, "uncaught: #{e.class}: #{e.message}")
end

scenarios_path = ARGV[0] || File.join(REPO_ROOT, "tests", "contract", "scenarios.json")
spec = JSON.parse(File.read(scenarios_path))
spec["scenarios"].each { |s| run_scenario(s) }

puts
if $failures.zero?
  puts "ALL CONTRACT SCENARIOS PASSED"
  exit 0
else
  puts "#{$failures} CONTRACT SCENARIO(S) FAILED"
  exit 1
end
