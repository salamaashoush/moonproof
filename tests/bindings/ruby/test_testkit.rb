# Testkit simulator test for the Moonproof Ruby binding.
# Exercises Chain, ChainContract, Artifact, Receipt, snapshots, batches,
# balances, and clock advancement natively from Ruby.

REPO_ROOT = File.expand_path("../../..", __dir__)
$LOAD_PATH.unshift File.join(REPO_ROOT, "bindings", "ffi", "ruby", "lib")
require_relative File.join(REPO_ROOT, "bindings", "ffi", "ruby", "lib", "moonproof")

COUNTER_IR_FIXTURE = File.join(
  REPO_ROOT, "crates", "runtime-ir", "tests", "fixtures", "counter.cbor"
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
assert_eq("night_token length", Moonproof.night_token.length, 64)

chain = Moonproof.simulator
assert_eq("chain.kind", chain.kind, "simulator")

counter = chain.deploy_artifact(artifact)
assert_eq("initial round == 0", counter.read("round").value, "0")

receipt = counter.tx("increment", [])
assert_eq("simulator tx_hash is nil", receipt.tx_hash, nil)
assert_eq("round == 1", counter.read("round").value, "1")

snap = chain.snapshot
bob = counter.as_account("bob")
assert_eq("bob account name", bob.account.name, "bob")
bob.call("increment", [])
assert_eq("round after bob == 2", counter.read("round").value, "2")

chain.revert(snap)
assert_eq("round after revert == 1", counter.read("round").value, "1")

batch = chain.begin_batch
counter.call_in_batch(batch, "increment", [])
assert_eq("live round unchanged before commit", counter.read("round").value, "1")
assert_eq("commit_batch returns nil on simulator", chain.commit_batch(batch), nil)
assert_eq("round after batch commit == 2", counter.read("round").value, "2")

alice = chain.holder_for_account("alice")
chain.fund(alice, "500", nil)
assert_eq("alice balance == 500", chain.balance(alice, nil), "500")

t0 = chain.now
chain.advance(60)
assert_eq("clock advanced 60s", chain.now, t0 + 60)

puts "\nALL RUBY TESTKIT CHECKS PASSED"
