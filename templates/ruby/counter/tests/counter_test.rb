# Simulator and network tests for the counter contract.
#
# Run via `moonproof test` (or `moonproof test --coverage` for circuit coverage).
# Switch chains without editing tests via `moonproof test --chain localdev --wallet dev`.

$LOAD_PATH.unshift(File.expand_path("../managed/counter/contract", __dir__))

require "minitest/autorun"
require "moonproof"
require "counter"

class CounterTest < Minitest::Test
  def test_starts_at_zero
    chain = Moonproof.chain_from_env
    counter = Counter.deploy(chain)
    assert_equal 0, counter.read_round
  end

  def test_increment_advances_round
    chain = Moonproof.chain_from_env
    counter = Counter.deploy(chain)
    counter.increment
    counter.increment
    assert_equal 2, counter.read_round
  end

  def test_anyone_may_increment
    chain = Moonproof.chain_from_env
    counter = Counter.deploy(chain)
    counter.as_account("bob").increment
    assert_equal 1, counter.read_round
  end

  def test_snapshot_and_revert
    chain = Moonproof.simulator
    counter = Counter.deploy(chain)
    chain.with_snapshot do
      counter.increment
      assert_equal 1, counter.read_round
    end
    assert_equal 0, counter.read_round
  end
end
