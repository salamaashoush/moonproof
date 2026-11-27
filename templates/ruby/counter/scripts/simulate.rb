# Deploy counter and run two increments on the configured chain.
#
# Run via `moonproof run scripts/simulate.rb` (simulator by default) or
# `moonproof run --network localdev --wallet dev scripts/simulate.rb`.

$LOAD_PATH.unshift(File.expand_path("../managed/counter/contract", __dir__))

require "moonproof"
require "counter"

chain = Moonproof.chain_from_env
counter = Counter.deploy(chain)
counter.increment
counter.as_account("bob").increment
puts "chain=#{chain.kind} address=#{counter.address} round=#{counter.read_round}"
