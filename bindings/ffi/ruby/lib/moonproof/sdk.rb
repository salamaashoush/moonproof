# Idiomatic Ruby facade layered over the generated UniFFI bindings (`native.rb`).
#
# Reopens Moonproof, Moonproof::Artifact, Moonproof::Chain, and Moonproof::Contract
# so Ruby users get native Ruby value coercion, block-scoped `batch` / `with_snapshot`
# / `with_prank` / `with_witness`, stateful invariant fuzzing DSL, and clean keyword
# arguments while keeping all generated symbols available.

module Moonproof
  NIGHT = night_token

  class << self
    # Load a compiled contract artifact from `.compact`, `managed/<name>/`, or `runtime-ir.cbor`.
    def load(path)
      load_artifact(path)
    end

    # Connect to a configured network (defaults to MOONPROOF_NETWORK / moonproof.toml).
    def connect(network = nil, wallet = nil, project_root: nil)
      if project_root
        connect_at_sync(project_root, network, wallet)
      else
        connect_sync(network, wallet)
      end
    end

    # Open the chain selected by MOONPROOF_CHAIN (simulator by default).
    def chain_from_env
      chain_from_env_sync
    end

    # Connect directly to a live Midnight network without requiring moonproof.toml.
    def connect_endpoint(
      indexer_uri:,
      node_ws_url:,
      network_id: "undeployed",
      proof_server_url: nil,
      wallet_mnemonic: nil,
      wallet_seed_hex: nil
    )
      cfg = NetworkEndpointConfig.new(
        indexer_uri: indexer_uri,
        node_ws_url: node_ws_url,
        network_id: network_id,
        proof_server_url: proof_server_url,
        wallet_mnemonic: wallet_mnemonic,
        wallet_seed_hex: wallet_seed_hex
      )
      connect_endpoint_sync(cfg)
    end

    # Build an off-chain Compact MerkleTreePath<depth, Bytes<32>> proof.
    def compact_merkle_path(depth, leaves, leaf_index)
      compact_merkle_tree_path_bytes32(depth, leaves, leaf_index)
    end

    # Decode and structurally inspect a hex- or byte-encoded ProvenTx.
    def inspect_proven_tx(tx)
      if tx.encoding == Encoding::ASCII_8BIT
        inspect_proven_tx_bytes(tx)
      else
        inspect_proven_tx_hex(tx)
      end
    end

    # Convert a native Ruby value into a Moonproof::RuntimeValue.
    def to_runtime_value(value)
      return value if value.is_a?(RuntimeValue)

      case value
      when nil
        RuntimeValue::NULL.new
      when TrueClass, FalseClass
        RuntimeValue::BOOL.new(value: value)
      when Integer
        RuntimeValue::INT.new(value: value.to_s)
      when String
        if value.encoding == Encoding::ASCII_8BIT
          RuntimeValue::BYTES.new(value: value)
        else
          RuntimeValue::STR.new(value: value)
        end
      when Array
        RuntimeValue::ARRAY.new(items: value.map { |v| to_runtime_value(v) })
      when Hash
        RuntimeValue::OBJECT.new(
          entries: value.map { |k, v| RuntimeValueEntry.new(key: k.to_s, value: to_runtime_value(v)) }
        )
      else
        raise TypeError, "cannot convert #{value.class} to Moonproof::RuntimeValue"
      end
    end

    # Convert a Moonproof::RuntimeValue into a native Ruby value.
    def from_runtime_value(rv)
      case rv
      when RuntimeValue::NULL then nil
      when RuntimeValue::BOOL then rv.value
      when RuntimeValue::INT then rv.value.to_i
      when RuntimeValue::BYTES then rv.value
      when RuntimeValue::STR then rv.value
      when RuntimeValue::ARRAY then rv.items.map { |i| from_runtime_value(i) }
      when RuntimeValue::OBJECT
        rv.entries.each_with_object({}) { |e, h| h[e.key] = from_runtime_value(e.value) }
      else
        rv
      end
    end
  end

  class Artifact
    alias audit static_audit

    # Run the static `MP001`–`MP005` privacy audit and raise on any findings.
    # Returns the `StaticAuditReportRecord` when clean.
    def assert_privacy_clean!
      assert_privacy_clean
    end
  end

  class StaticAuditReportRecord
    def clean? = @clean
  end

  class ContractStateDiffRecord
    def empty? = @is_empty
  end

  class InvariantReportDto
    def passed? = @passed
    def ok? = @passed
  end

  class ActionRecordDto
    def reverted? = @reverted
  end

  class WitnessCallRecord
    def args_value = Moonproof.from_runtime_value(@args)
    def observed_value = Moonproof.from_runtime_value(@observed)
    def next_private_state_value = Moonproof.from_runtime_value(@next_private_state)
  end

  # Fluent / block-DSL builder for stateful invariant fuzzing + shrinking.
  class InvariantSuite
    DEFAULT_RUNS = 32
    DEFAULT_DEPTH = 16
    DEFAULT_SEED = 0x5EED_0001
    DEFAULT_MAX_SHRINK_STEPS = 64

    def initialize(chain, runs: nil, depth: nil, seed: nil, max_shrink_steps: nil)
      @chain = chain
      @runs = runs
      @depth = depth
      @seed = seed
      @max_shrink_steps = max_shrink_steps
      @actions = []
      @invariants = []
    end

    # Register a weighted stateful action. Raising `StandardError` counts as an
    # expected revert (ignored during fuzzing and stripped during shrinking).
    def action(name, weight: 1, &block)
      raise ArgumentError, "action `#{name}` requires a block" unless block

      @actions << { name: name.to_s, weight: weight.to_i, block: block }
      self
    end

    # Register an invariant check. Raising an exception or returning `false`
    # reports a violation and triggers delta-debugging shrinking.
    def invariant(name, &block)
      raise ArgumentError, "invariant `#{name}` requires a block" unless block

      @invariants << { name: name.to_s, block: block }
      self
    end

    # Execute the invariant fuzzing campaign and return an `InvariantReportDto`.
    def run(runs: nil, depth: nil, seed: nil, max_shrink_steps: nil)
      cfg = InvariantConfigRecord.new(
        runs: (runs.nil? ? (@runs || DEFAULT_RUNS) : runs).to_i,
        depth: (depth.nil? ? (@depth || DEFAULT_DEPTH) : depth).to_i,
        seed: (seed.nil? ? (@seed || DEFAULT_SEED) : seed).to_i,
        max_shrink_steps: (max_shrink_steps.nil? ? (@max_shrink_steps || DEFAULT_MAX_SHRINK_STEPS) : max_shrink_steps).to_i
      )
      specs = @actions.map { |a| InvariantActionSpec.new(name: a[:name], weight: a[:weight]) }
      inv_names = @invariants.map { |i| i[:name] }
      session = @chain.begin_invariants(specs, inv_names, cfg)

      inv_errors = [StandardError]
      inv_errors << Minitest::Assertion if defined?(Minitest::Assertion)

      loop do
        step = session.next_step_sync
        if step.run_action?
          action = @actions.fetch(step.action_index)
          begin
            res = invoke_action(action[:block], step)
            session.submit_action_sync(true, format_action_detail(res))
          rescue StandardError => e
            session.submit_action_sync(false, e.message.to_s)
          end
        elsif step.check_invariant?
          inv = @invariants.fetch(step.invariant_index)
          begin
            res = inv[:block].call
            if res == false
              session.submit_invariant_sync("invariant `#{step.invariant_name}` returned false")
            else
              session.submit_invariant_sync(nil)
            end
          rescue *inv_errors => e
            msg = e.message.to_s
            msg = "invariant `#{step.invariant_name}` raised #{e.class}" if msg.empty?
            session.submit_invariant_sync(msg)
          end
        elsif step.finished?
          return step.report
        else
          raise RuntimeError, "unexpected InvariantStep: #{step.inspect}"
        end
      end
    end

    private

    def invoke_action(block, step)
      case block.arity
      when 0 then block.call
      when 1, -1 then block.call(step.step_seed)
      else block.call(step.step_seed, step.step_index)
      end
    end

    def format_action_detail(res)
      case res
      when String then res
      when Symbol, Numeric then res.to_s
      else ""
      end
    end
  end

  class Chain
    def deploy(contract, as: nil, args: nil, private_state: nil, witnesses: nil)
      account_name = as.is_a?(Account) ? as.name : as
      has_opts = !account_name.nil? || !args.nil? || !private_state.nil? || !witnesses.nil?
      opts = DeployOptions.new(
        account: account_name,
        args: args.nil? ? nil : Moonproof.to_runtime_value(args),
        private_state: private_state.nil? ? nil : Moonproof.to_runtime_value(private_state)
      )
      if contract.is_a?(Artifact)
        has_opts ? deploy_artifact_with_sync(contract, opts, witnesses) : deploy_artifact_sync(contract)
      else
        has_opts ? deploy_with_sync(contract.to_s, opts, witnesses) : deploy_sync(contract.to_s)
      end
    end

    def join(contract, address, private_state: nil, witnesses: nil)
      ps = private_state.nil? ? nil : Moonproof.to_runtime_value(private_state)
      has_opts = !ps.nil? || !witnesses.nil?
      if contract.is_a?(Artifact)
        has_opts ? join_artifact_with_sync(contract, address, ps, witnesses) : join_artifact_sync(contract, address)
      else
        has_opts ? join_with_sync(contract.to_s, address, ps, witnesses) : join_sync(contract.to_s, address)
      end
    end

    def fund(holder, amount, token: nil)
      fund_sync(resolve_holder(holder), amount.to_s, token)
    end

    def deal(holder, amount, token: nil)
      deal_sync(resolve_holder(holder), amount.to_s, token)
    end

    def balance(holder, token: nil)
      balance_sync(resolve_holder(holder), token).to_i
    end

    def now
      now_sync
    end

    def advance(seconds)
      advance_sync(seconds)
    end

    def warp(timestamp_secs)
      warp_sync(timestamp_secs.to_i)
    end

    def zkir_check=(enabled)
      set_zkir_check(enabled)
    end

    def zkir_check?
      zkir_check_enabled
    end

    def prank(account)
      prank_sync(resolve_account(account))
    end

    def start_prank(account)
      start_prank_sync(resolve_account(account))
    end

    def stop_prank
      stop_prank_sync
    end

    # Impersonate `account` for the duration of the block, always calling `stop_prank` in `ensure`.
    def with_prank(account)
      acc = resolve_account(account)
      start_prank_sync(acc)
      begin
        yield acc
      ensure
        stop_prank_sync
      end
    end

    def snapshot
      snapshot_sync
    end

    def revert(snapshot_id)
      revert_sync(snapshot_id)
    end

    def diff_since(snapshot_id)
      diff_since_sync(snapshot_id)
    end

    def profiler_summary
      profiler_summary_sync
    end

    def profiler_table
      profiler_table_sync
    end

    def profiler_json
      profiler_json_sync
    end

    def reset_profiler
      reset_profiler_sync
    end

    def inspect_all_ledgers
      inspect_all_ledgers_sync
    end

    # Build and optionally execute a stateful invariant fuzzing suite.
    #
    # With a block: evaluates the DSL (`block.arity == 1 ? yield(suite) : suite.instance_eval(&block)`)
    # and runs immediately, returning an `InvariantReportDto`.
    # Without a block: returns an `InvariantSuite` for fluent `.action(...).invariant(...).run(...)`.
    def invariants(runs: nil, depth: nil, seed: nil, max_shrink_steps: nil, &block)
      suite = InvariantSuite.new(self, runs: runs, depth: depth, seed: seed, max_shrink_steps: max_shrink_steps)
      return suite unless block

      if block.arity == 1
        yield suite
      else
        suite.instance_eval(&block)
      end
      suite.run
    end

    # Execute a block inside an atomic batch; commits on return, aborts on exception.
    def batch
      batch_id = begin_batch_sync
      begin
        yield batch_id
      rescue StandardError
        abort_batch_sync(batch_id)
        raise
      end
      commit_batch_sync(batch_id)
    end

    # Save a snapshot, yield, and always revert in ensure.
    def with_snapshot
      snap = snapshot_sync
      begin
        yield snap
      ensure
        revert_sync(snap)
      end
    end

    private

    def resolve_holder(target)
      case target
      when HolderRef then target
      when Contract then target.holder
      when ContractHandle then target.contract.holder
      when Account then HolderRef::USER.new(address: target.user_address_hex)
      when String then holder_for_account(target)
      when Symbol then holder_for_account(target.to_s)
      else raise TypeError, "unsupported holder: #{target.class}"
      end
    end

    def resolve_account(target)
      case target
      when Account then target
      when String, Symbol then account(target.to_s)
      else raise TypeError, "unsupported account: #{target.class}"
      end
    end
  end

  class Contract
    def call(circuit, *args)
      rv_args = args.map { |a| Moonproof.to_runtime_value(a) }
      Moonproof.from_runtime_value(call_sync(circuit.to_s, rv_args))
    end

    def tx(circuit, *args)
      rv_args = args.map { |a| Moonproof.to_runtime_value(a) }
      tx_sync(circuit.to_s, rv_args)
    end

    def tx_with_diff(circuit, *args)
      rv_args = args.map { |a| Moonproof.to_runtime_value(a) }
      call_with_diff_sync(circuit.to_s, rv_args)
    end

    def call_with_diff(circuit, args = [])
      arg_list = args.is_a?(Array) ? args : [args]
      rv_args = arg_list.map { |a| Moonproof.to_runtime_value(a) }
      call_with_diff_sync(circuit.to_s, rv_args)
    end

    def set_witness(name, value)
      set_witness_sync(name.to_s, Moonproof.to_runtime_value(value))
    end

    def set_witness_with_state(name, value, next_state)
      set_witness_with_state_sync(
        name.to_s,
        Moonproof.to_runtime_value(value),
        Moonproof.to_runtime_value(next_state)
      )
    end

    def set_witness_sequence(name, values)
      rv_values = values.map { |v| Moonproof.to_runtime_value(v) }
      set_witness_sequence_sync(name.to_s, rv_values)
    end

    def remove_witness(name)
      remove_witness_sync(name.to_s)
    end

    def clear_witnesses
      clear_witnesses_sync
    end

    def witness_calls
      witness_calls_sync
    end

    def clear_witness_log
      clear_witness_log_sync
    end

    def snapshot_witnesses
      snapshot_witnesses_sync
    end

    def revert_witnesses(snap)
      revert_witnesses_sync(snap)
    end

    # Snapshot witnesses, apply temporary overrides (hash and/or keyword args),
    # yield, and always revert witnesses in `ensure`.
    def with_witness(overrides = nil, **kw_overrides)
      merged = {}
      if overrides.is_a?(Hash)
        overrides.each { |k, v| merged[k.to_s] = v }
      elsif !overrides.nil?
        raise ArgumentError, "with_witness expects a Hash or keyword arguments, got #{overrides.class}"
      end
      kw_overrides.each { |k, v| merged[k.to_s] = v }

      snap = snapshot_witnesses_sync
      begin
        merged.each { |name, val| set_witness(name, val) }
        yield self
      ensure
        revert_witnesses_sync(snap)
      end
    end

    def static_audit
      static_audit_sync
    end

    alias audit static_audit

    def assert_privacy_clean
      assert_privacy_clean_sync
    end

    def assert_privacy_clean!
      assert_privacy_clean_sync
    end

    def prove(circuit, *args)
      rv_args = args.map { |a| Moonproof.to_runtime_value(a) }
      prove_sync(circuit.to_s, rv_args)
    end

    def merkle_path(field, leaf, index: nil)
      rv = merkle_path_sync(field.to_s, Moonproof.to_runtime_value(leaf), index)
      rv.nil? ? nil : Moonproof.from_runtime_value(rv)
    end

    def call_in_batch(batch_id, circuit, *args)
      rv_args = args.map { |a| Moonproof.to_runtime_value(a) }
      call_in_batch_sync(batch_id, circuit.to_s, rv_args)
    end

    def read(field)
      Moonproof.from_runtime_value(read_sync(field.to_s))
    end

    def state
      Moonproof.from_runtime_value(state_sync)
    end

    def private_state
      Moonproof.from_runtime_value(private_state_sync)
    end

    def public_state
      public_state_sync
    end

    def exposes?(secret)
      case secret
      when Integer
        exposes_int_sync(secret.to_s)
      when String
        if secret.encoding == Encoding::ASCII_8BIT
          exposes_bytes_sync(secret)
        else
          exposes_string_sync(secret)
        end
      else
        raise TypeError, "secret must be Integer or String"
      end
    end
  end

  # Declarative hash/block-backed Witnesses implementation with native Ruby coercion.
  class WitnessMap < Witnesses
    def initialize(handlers = {})
      @handlers = handlers.transform_keys(&:to_s)
    end

    def on(name, &block)
      @handlers[name.to_s] = block
      self
    end

    def invoke(witness_name, args, private_state)
      handler = @handlers[witness_name]
      raise ContractRuntimeError::Runtime.new(details: "unexpected witness `#{witness_name}`") unless handler

      res = if handler.respond_to?(:call)
              case handler.arity
              when 0 then handler.call
              when 1 then handler.call(Moonproof.from_runtime_value(args))
              else handler.call(Moonproof.from_runtime_value(args), Moonproof.from_runtime_value(private_state))
              end
            else
              handler
            end

      return res if res.is_a?(WitnessInvocation)
      return WitnessInvocation.new(observed: res.runtime_value, next_private_state: private_state) if res.is_a?(CompactMerklePathProof)

      WitnessInvocation.new(observed: Moonproof.to_runtime_value(res), next_private_state: private_state)
    end
  end

  # Compact off-chain cryptography and encoding helpers matching Compact builtins.
  module CompactCrypto
    module_function

    def pad32(label) = Moonproof.compact_pad32(label)
    def field_bytes32(value) = Moonproof.compact_field_bytes32(value)
    def persistent_hash(chunks) = Moonproof.compact_persistent_hash(chunks)
    def degrade_to_transient(bytes32) = Moonproof.compact_degrade_to_transient(bytes32)
    def transient_hash(fields) = Moonproof.compact_transient_hash(fields)
    def leaf_hash(leaf) = Moonproof.compact_leaf_hash_bytes32(leaf)
    def merkle_path(depth, leaves, leaf_index) = Moonproof.compact_merkle_tree_path_bytes32(depth, leaves, leaf_index)
    def owner_either_coin_pk(coin_public_key) = Moonproof.compact_owner_either_coin_pk(coin_public_key)
    def owner_either_contract(contract_address) = Moonproof.compact_owner_either_contract(contract_address)
  end

  # Shared execution context records and base handle for codegen-emitted contracts.
  CircuitContext = Struct.new(
    :contract_address_bytes, :contract_state_bytes,
    :private_state, :coin_public_key_bytes, :current_time_secs,
    :ledger_parameters_bytes, keyword_init: true
  )
  CircuitResults = Struct.new(:result, :context, :input_bytes, :output_bytes, keyword_init: true)
  ConstructorContext = Struct.new(:initial_private_state, :coin_public_key_bytes, :signing_key_bytes, keyword_init: true)
  ConstructorResult = Struct.new(:initial_contract_state_bytes, :initial_private_state, keyword_init: true)

  def self.run_initialize(executable, ctx, args)
    record = ConstructorContextRecord.new(
      initial_private_state: to_runtime_value(ctx.initial_private_state),
      coin_public_key_bytes: ctx.coin_public_key_bytes,
      signing_key_bytes: ctx.signing_key_bytes
    )
    res = executable.initialize_blocking(record, args)
    ConstructorResult.new(
      initial_contract_state_bytes: res.initial_contract_state_bytes,
      initial_private_state: from_runtime_value(res.initial_private_state)
    )
  end

  def self.run_circuit(executable, circuit_name, ctx, args)
    record = CircuitCallContextRecord.new(
      contract_address_bytes: ctx.contract_address_bytes,
      private_state: to_runtime_value(ctx.private_state),
      coin_public_key_bytes: ctx.coin_public_key_bytes,
      current_time_secs: ctx.current_time_secs.to_i,
      ledger_parameters_bytes: ctx.ledger_parameters_bytes
    )
    res = executable.execute_circuit_blocking(circuit_name, record, ctx.contract_state_bytes, args)
    next_ctx = CircuitContext.new(
      contract_address_bytes: ctx.contract_address_bytes,
      contract_state_bytes: res.next_contract_state_bytes,
      private_state: from_runtime_value(res.next_private_state),
      coin_public_key_bytes: ctx.coin_public_key_bytes,
      current_time_secs: ctx.current_time_secs,
      ledger_parameters_bytes: ctx.ledger_parameters_bytes
    )
    CircuitResults.new(
      result: res.result,
      context: next_ctx,
      input_bytes: res.input_bytes,
      output_bytes: res.output_bytes
    )
  end

  # Shared base class for codegen-emitted typed contract handles.
  class ContractHandle
    attr_reader :contract

    def initialize(contract)
      @contract = contract
    end

    def address = @contract.address
    def name = @contract.name
    def holder = @contract.holder
    def state = @contract.state
    def private_state = @contract.private_state
    def public_state = @contract.public_state

    def set_witness(name, value) = @contract.set_witness(name, value)
    def set_witness_with_state(name, value, next_state) = @contract.set_witness_with_state(name, value, next_state)
    def set_witness_sequence(name, values) = @contract.set_witness_sequence(name, values)
    def remove_witness(name) = @contract.remove_witness(name)
    def clear_witnesses = @contract.clear_witnesses
    def witness_calls = @contract.witness_calls
    def clear_witness_log = @contract.clear_witness_log
    def snapshot_witnesses = @contract.snapshot_witnesses
    def revert_witnesses(snap) = @contract.revert_witnesses(snap)

    def with_witness(overrides = nil, **kw_overrides, &block)
      @contract.with_witness(overrides, **kw_overrides) do
        yield self if block
      end
    end

    def tx_with_diff(circuit, *args) = @contract.tx_with_diff(circuit, *args)
    def call_with_diff(circuit, args = []) = @contract.call_with_diff(circuit, args)
    def static_audit = @contract.static_audit
    def audit = @contract.audit
    def assert_privacy_clean = @contract.assert_privacy_clean
    def assert_privacy_clean! = @contract.assert_privacy_clean!
  end
end
