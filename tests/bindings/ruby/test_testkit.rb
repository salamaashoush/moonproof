# Idiomatic Ruby SDK test exercising Moonproof::Chain, Moonproof::Contract,
# native value coercion, block-scoped batch/with_snapshot, and keystore helpers.

REPO_ROOT = File.expand_path("../../..", __dir__)
$LOAD_PATH.unshift File.join(REPO_ROOT, "bindings", "ffi", "ruby", "lib")
require_relative File.join(REPO_ROOT, "bindings", "ffi", "ruby", "lib", "moonproof")

COUNTER_IR_FIXTURE = File.join(
  REPO_ROOT, "crates", "runtime-ir", "tests", "fixtures", "counter.mpir"
)

def assert_eq(label, actual, expected)
  if actual == expected
    puts "ok    #{label}"
  else
    abort "FAIL  #{label} — expected #{expected.inspect}, got #{actual.inspect}"
  end
end

ir = File.binread(COUNTER_IR_FIXTURE)
artifact = Moonproof.artifact_from_bytes("counter", ir, {})
assert_eq("artifact.name", artifact.name, "counter")
assert_eq("artifact.circuits includes increment", artifact.circuits.include?("increment"), true)
assert_eq("NIGHT length", Moonproof::NIGHT.length, 64)

chain = Moonproof.simulator
assert_eq("chain.kind", chain.kind, "simulator")

counter = chain.deploy(artifact)
assert_eq("initial round == 0", counter.read("round"), 0)

receipt = counter.tx("increment")
assert_eq("simulator tx_hash is nil", receipt.tx_hash, nil)
assert_eq("round == 1", counter.read("round"), 1)

chain.with_snapshot do
  bob = counter.as_account("bob")
  assert_eq("bob account name", bob.account.name, "bob")
  bob.call("increment")
  assert_eq("round after bob == 2", counter.read("round"), 2)
end
assert_eq("round after revert == 1", counter.read("round"), 1)

landed = chain.batch do |batch_id|
  counter.call_in_batch(batch_id, "increment")
  assert_eq("live round unchanged before commit", counter.read("round"), 1)
end
assert_eq("commit_batch returns nil on simulator", landed, nil)
assert_eq("round after batch commit == 2", counter.read("round"), 2)

chain.fund("alice", 500)
assert_eq("alice balance == 500", chain.balance("alice"), 500)

t0 = chain.now
chain.advance(60)
assert_eq("clock advanced 60s", chain.now, t0 + 60)

phrase = Moonproof.generate_mnemonic(24)
assert_eq("validate_mnemonic(generated)", Moonproof.validate_mnemonic(phrase), true)

puts "\nALL RUBY TESTKIT CHECKS PASSED"
