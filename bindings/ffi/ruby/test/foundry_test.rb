# frozen_string_literal: true

require "json"
require "minitest/autorun"
require "moonproof"

class MoonproofFoundryTest < Minitest::Test
  REPO_ROOT = File.expand_path("../../../..", __dir__)
  FIXTURES_DIR = File.join(REPO_ROOT, "crates/test-fixtures/contracts")
  SHIELDED_VAULT_MPIR = File.join(REPO_ROOT, "crates/zkir-compiler/tests/fixtures/pact_shielded_vault.mpir")

  def fixture(name)
    Moonproof.load(File.join(FIXTURES_DIR, name))
  end

  def shielded_vault_artifact
    Moonproof.artifact_from_bytes("shielded_vault", File.binread(SHIELDED_VAULT_MPIR), {})
  end

  def contract_ref(contract)
    hex = contract.holder.address
    { "bytes" => [hex].pack("H*") }
  end

  def dummy_shielded_coin(value)
    {
      "nonce" => "\x11".b * 32,
      "color" => "\x22".b * 32,
      "value" => value
    }
  end

  # =========================================================================
  # 1. Live ZKIR v3.2 verification (single & cross-contract call trees)
  # =========================================================================
  def test_1_live_zkir_v3_2_verification
    chain = Moonproof.simulator
    refute chain.zkir_check?, "zkir_check should default to false"

    chain.zkir_check = true
    assert chain.zkir_check?, "zkir_check= should enable live ZKIR verification"

    adder = chain.deploy(fixture("adder"))
    caller = chain.deploy(fixture("adder_caller"), args: contract_ref(adder))

    direct = adder.tx("add", 5)
    assert_equal 1, direct.zkir_reports.length
    report = direct.zkir_reports.first
    assert_equal "add", report.circuit
    assert_operator report.instruction_count, :>, 0
    assert_operator report.halo2_k, :>, 0

    cross = caller.tx("add", 7)
    assert_equal 1, cross.calls.length
    assert_equal 2, cross.zkir_reports.length
    cross.zkir_reports.each do |r|
      assert_equal "add", r.circuit
      assert_operator r.instruction_count, :>, 0
      assert_operator r.halo2_k, :>, 0
    end

    summary = chain.profiler_summary
    assert_equal 2, summary.length
    assert summary.all? { |p| !p.zkir_instructions.nil? && p.zkir_instructions > 0 }
    assert summary.all? { |p| !p.halo2_k.nil? && p.halo2_k > 0 }

    chain.set_zkir_check(false)
    refute chain.zkir_check?

    unchecked = adder.tx("add", 1)
    assert_empty unchecked.zkir_reports
  end

  # =========================================================================
  # 2. Scoped with_witness, set_witness_sequence, witness_calls log & revert
  # =========================================================================
  def test_2_layered_witnesses_with_witness_sequence_and_log
    chain = Moonproof.simulator

    fallback = Moonproof::WitnessMap.new.on("localCount") do |_args, priv_state|
      Moonproof::WitnessInvocation.new(
        observed: Moonproof.to_runtime_value(priv_state),
        next_private_state: Moonproof.to_runtime_value(priv_state + 1)
      )
    end

    registry = chain.deploy(fixture("registry"), private_state: 10, witnesses: fallback)

    # Fallback host witness executes and is logged.
    assert_equal 10, registry.call("incrementBy", 2)
    assert_equal 11, registry.private_state
    calls = registry.witness_calls
    assert_equal 1, calls.length
    assert_equal "localCount", calls[0].name
    assert_equal 10, calls[0].observed_value
    assert_equal 11, calls[0].next_private_state_value

    # Scoped keyword-arg `with_witness` overrides temporarily and reverts in `ensure`.
    inner_res = registry.with_witness(localCount: 777) do
      registry.call("incrementBy", 2)
    end
    assert_equal 777, inner_res
    assert_equal 11, registry.private_state

    # Hash positional-arg `with_witness` reverts even when the block raises!
    assert_raises(RuntimeError) do
      registry.with_witness({ "localCount" => 555 }) do
        assert_equal 555, registry.call("incrementBy", 1)
        raise "boom inside with_witness"
      end
    end

    # After `with_witness`, witness log & overrides are reverted to snapshot; fallback runs.
    assert_equal 1, registry.witness_calls.length
    assert_equal 11, registry.call("incrementBy", 1)
    assert_equal 12, registry.private_state

    # `set_witness_with_state` explicitly rotates private state.
    registry.set_witness_with_state("localCount", 888, 50)
    assert_equal 888, registry.call("incrementBy", 1)
    assert_equal 50, registry.private_state

    # `set_witness_sequence` + `snapshot_witnesses` / `revert_witnesses` rewinds cursor & log.
    registry.set_witness_sequence("localCount", [100, 200])
    assert_equal 100, registry.call("incrementBy", 1)

    wsnap = registry.snapshot_witnesses
    log_len_at_snap = registry.witness_calls.length
    assert_equal 4, log_len_at_snap

    assert_equal 200, registry.call("incrementBy", 1)
    registry.revert_witnesses(wsnap)
    assert_equal log_len_at_snap, registry.witness_calls.length
    assert_equal 200, registry.call("incrementBy", 1)

    # `ContractHandle` delegates witness overrides & scoped `with_witness` cleanly.
    handle = Moonproof::ContractHandle.new(registry)
    handle.with_witness(localCount: 333) do |h|
      assert_same handle, h
      assert_equal 333, registry.call("incrementBy", 1)
    end

    # `remove_witness`, `clear_witnesses`, `clear_witness_log`.
    registry.remove_witness("localCount")
    assert_equal 50, registry.call("incrementBy", 1)
    assert_equal 51, registry.private_state

    registry.clear_witnesses
    registry.clear_witness_log
    assert_empty registry.witness_calls
  end

  # =========================================================================
  # 3. tx_with_diff / call_with_diff + diff_since + inspect_all_ledgers
  # =========================================================================
  def test_3_state_diffs_and_inspect_all_ledgers
    chain = Moonproof.simulator
    adder = chain.deploy(fixture("adder"))
    caller = chain.deploy(fixture("adder_caller"), args: contract_ref(adder))

    baseline = chain.snapshot

    # Cross-contract `tx_with_diff` returns `CallWithDiffResult` covering both contracts.
    res = caller.tx_with_diff("add", 4)
    assert_instance_of Moonproof::CallWithDiffResult, res
    assert_equal res.diffs, res.receipt.state_diffs
    assert_equal 2, res.diffs.length

    adder_diff = res.diffs.find { |d| d.contract_name == "adder" }
    refute_nil adder_diff
    refute adder_diff.is_empty
    refute adder_diff.empty?
    total_change = adder_diff.changes.find { |c| c.field == "total" }
    refute_nil total_change
    assert_equal "modified", total_change.kind
    assert_includes adder_diff.pretty, "adder ("
    assert_includes adder_diff.pretty, "~ total:"

    # `call_with_diff` with array args also works (and via ContractHandle).
    adder_handle = Moonproof::ContractHandle.new(adder)
    direct_res = adder_handle.call_with_diff("add", [2])
    assert_equal 1, direct_res.diffs.length
    assert_equal "adder", direct_res.diffs.first.contract_name

    # Deploy a new contract after `baseline` and mutate it.
    counter = chain.deploy(fixture("counter"))
    counter.call("increment")

    since = chain.diff_since(baseline)
    counter_diff = since.find { |d| d.contract_name == "counter" }
    refute_nil counter_diff
    round_change = counter_diff.changes.find { |c| c.field == "round" }
    refute_nil round_change
    assert_equal "added", round_change.kind
    assert_equal "1", round_change.after
    assert_includes counter_diff.pretty, "+ round: 1"

    # `inspect_all_ledgers` returns all 3 deployed contracts with pretty field values.
    ledgers = chain.inspect_all_ledgers
    assert_equal 3, ledgers.length
    counter_snap = ledgers.find { |l| l.contract_name == "counter" }
    refute_nil counter_snap
    assert_equal "1", counter_snap.fields["round"]
  end

  # =========================================================================
  # 4. Static privacy audit (`audit` / `assert_privacy_clean!`) clean vs MP001
  # =========================================================================
  def test_4_static_privacy_audit_clean_vs_leaky
    clean_art = shielded_vault_artifact
    clean_report = clean_art.static_audit
    assert clean_report.clean?
    assert_empty clean_report.findings
    assert_equal "shielded_vault", clean_report.contract_name

    asserted_report = clean_art.assert_privacy_clean!
    assert asserted_report.clean?

    leaky_art = fixture("registry")
    leaky_report = leaky_art.audit
    refute leaky_report.clean?
    assert leaky_report.findings.any? { |f| f.rule_id == "MP001" },
           "expected MP001 finding in registry, got: #{leaky_report.findings.map(&:rule_id).inspect}"

    err = assert_raises(Moonproof::TestkitError::Verify) { leaky_art.assert_privacy_clean! }
    assert_includes err.message, "MP001"

    # Deployed contracts & ContractHandle also expose `audit` / `assert_privacy_clean!`.
    chain = Moonproof.simulator
    owner_id = Moonproof::CompactCrypto.persistent_hash(["\x42".b * 32])
    clean_contract = chain.deploy(clean_art, args: owner_id)
    leaky_contract = chain.deploy(leaky_art, private_state: 0)

    assert clean_contract.audit.clean?
    assert clean_contract.assert_privacy_clean!.clean?

    leaky_handle = Moonproof::ContractHandle.new(leaky_contract)
    refute leaky_handle.audit.clean?
    assert leaky_handle.static_audit.findings.any? { |f| f.rule_id == "MP001" }
    contract_err = assert_raises(Moonproof::TestkitError::Verify) { leaky_handle.assert_privacy_clean! }
    assert_includes contract_err.message, "MP001"
  end

  # =========================================================================
  # 5. 5D Profiler + Cheatcodes (`warp`, `deal`, `prank`/`with_prank`, `with_snapshot`)
  # =========================================================================
  def test_5_profiler_and_cheatcodes
    chain = Moonproof.simulator
    bob = chain.account("bob")

    # 1. `warp` unlocks a timelock at an exact Unix timestamp.
    start_now = chain.now
    unlock_at = start_now + 3_600
    next_nonce = Moonproof::WitnessMap.new.on("nextNonce") do |_args, nonce|
      Moonproof::WitnessInvocation.new(
        observed: Moonproof.to_runtime_value(nonce),
        next_private_state: Moonproof.to_runtime_value(nonce + 1)
      )
    end
    timelock = chain.deploy(fixture("timelock"), args: unlock_at, private_state: 0, witnesses: next_nonce)
    assert_raises(Moonproof::TestkitError::Reverted) { timelock.call("open") }

    chain.warp(unlock_at + 1)
    assert_equal unlock_at + 1, chain.now
    timelock.call("open")

    # 2. `deal` sets exact balances + `prank` & block-scoped `with_prank`.
    deposit = chain.deploy(fixture("token_deposit"))
    chain.deal(bob, 500)
    assert_equal 500, chain.balance(bob)
    # Re-dealing replaces rather than increments.
    chain.deal(bob, 300)
    assert_equal 300, chain.balance(bob)
    assert_equal 0, chain.balance("alice")

    # Without prank, alice has 0 NIGHT -> overspend error.
    assert_raises(Moonproof::TestkitError::Call) { deposit.call("deposit", dummy_shielded_coin(10), 100) }

    # One-shot `prank(bob)` applies to a single call.
    chain.prank(bob)
    deposit.call("deposit", dummy_shielded_coin(10), 100)
    assert_equal 200, chain.balance(bob)

    # Next call falls back to alice -> fails again.
    assert_raises(Moonproof::TestkitError::Call) { deposit.call("deposit", dummy_shielded_coin(10), 100) }

    # Scoped `with_prank(bob)` applies across multiple calls and ALWAYS stops in `ensure`.
    assert_raises(RuntimeError) do
      chain.with_prank(bob) do
        deposit.call("deposit", dummy_shielded_coin(10), 100)
        deposit.call("deposit", dummy_shielded_coin(10), 100)
        raise "simulated error inside with_prank"
      end
    end
    assert_equal 0, chain.balance(bob)

    # Even after exception inside `with_prank`, prank was stopped cleanly!
    chain.deal(bob, 100)
    assert_raises(Moonproof::TestkitError::Call) { deposit.call("deposit", dummy_shielded_coin(10), 100) }

    # 3. `with_snapshot` rolls back all mutations on normal return AND on exception.
    counter = chain.deploy(fixture("counter"))
    inside = chain.with_snapshot do
      counter.call("increment")
      counter.call("increment")
      counter.read("round")
    end
    assert_equal 2, inside
    assert_equal 0, counter.read("round")

    assert_raises(RuntimeError) do
      chain.with_snapshot do
        counter.call("increment")
        assert_equal 1, counter.read("round")
        raise "rollback me"
      end
    end
    assert_equal 0, counter.read("round")

    # 4. 5D Profiler summary, table, JSON, and reset.
    summary = chain.profiler_summary
    refute_empty summary
    table = chain.profiler_table
    assert_includes table, "Contract"
    assert_includes table, "timelock"
    assert_includes table, "counter"

    parsed = JSON.parse(chain.profiler_json)
    assert_operator parsed.fetch("total_calls"), :>=, 6
    assert_operator parsed.fetch("total_failures"), :>=, 3

    chain.reset_profiler
    assert_empty chain.profiler_summary
  end

  # =========================================================================
  # 6. Stateful Ruby block DSL `chain.invariants` (pass + delta-debug shrink)
  # =========================================================================
  def test_6_stateful_invariant_fuzzing_block_dsl_and_shrinking
    vault_art = shielded_vault_artifact
    owner_sk = "\x42".b * 32
    owner_id = Moonproof::CompactCrypto.persistent_hash([owner_sk])

    chain = Moonproof.simulator
    vault = chain.deploy(vault_art, args: owner_id)
    vault.set_witness("wit_guard_sk", owner_sk)

    # Part A: Passing campaign via `instance_eval` Ruby block DSL.
    pass_report = chain.invariants(runs: 8, depth: 8, seed: 0xCAFE_0001) do
      action("deposit", weight: 3) do |seed|
        amount = (seed % 10) + 1
        vault.call("deposit", amount)
        "amount=#{amount}"
      end

      action("forged_deposit", weight: 2) do |seed|
        amount = (seed % 5) + 1
        vault.with_witness(wit_guard_sk: "\x99".b * 32) do
          vault.call("deposit", amount)
        end
      end

      invariant("total_non_negative_and_bounded") do
        total = vault.read("total")
        raise "unexpected total #{total}" if total > 500
      end
    end

    assert pass_report.passed?, pass_report.pretty
    assert_equal 8, pass_report.runs_executed
    assert_operator pass_report.reverts_ignored, :>, 0
    assert_nil pass_report.failure
    assert_equal 0, vault.read("total"), "chain must be restored after passing campaign"

    # Part B: Failing campaign with delta-debugging shrinking via `yield(suite)` block style.
    fail_report = chain.invariants(runs: 20, depth: 12, seed: 0xDEAD_BEEF, max_shrink_steps: 64) do |s|
      s.action("small_deposit", weight: 3) do |seed|
        amount = (seed % 5) + 1
        vault.call("deposit", amount)
        "amount=#{amount}"
      end

      s.action("large_deposit", weight: 2) do |seed|
        amount = 15 + (seed % 11)
        vault.call("deposit", amount)
        "amount=#{amount}"
      end

      s.action("forged_deposit", weight: 2) do |seed|
        amount = (seed % 10) + 1
        vault.with_witness(wit_guard_sk: "\x99".b * 32) do
          vault.call("deposit", amount)
        end
      end

      s.invariant("total_below_40") do
        total = vault.read("total")
        raise "vault total reached #{total} >= 40" if total >= 40
      end
    end

    refute fail_report.passed?
    failure = fail_report.failure
    refute_nil failure
    assert_equal "total_below_40", failure.invariant_name
    assert_includes failure.detail, ">= 40"
    refute_empty failure.minimal_sequence
    assert_operator failure.minimal_sequence.length, :<=, failure.original_sequence.length
    assert failure.minimal_sequence.none?(&:reverted?), "shrunk sequence should strip reverted actions"
    refute_empty failure.state_diffs, "failure should attach state_diffs"
    assert failure.state_diffs.any? { |d| d.contract_name == "shielded_vault" }
    assert_equal 0, vault.read("total"), "chain must be restored after failing campaign"

    # Part C: Fluent chaining without block + returning `false` from invariant.
    fluent_report = chain.invariants
                         .action("big_deposit", weight: 1) { |_seed| vault.call("deposit", 25) }
                         .invariant("total_under_20") { vault.read("total") < 20 }
                         .run(runs: 4, depth: 4, seed: 42)
    refute fluent_report.passed?
    assert_equal "total_under_20", fluent_report.failure.invariant_name
    assert_equal 1, fluent_report.failure.minimal_sequence.length
    assert_equal 0, vault.read("total")
  end
end
