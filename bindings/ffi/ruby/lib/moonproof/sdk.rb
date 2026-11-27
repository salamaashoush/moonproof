# Idiomatic Ruby facade layered over the generated UniFFI bindings (`native.rb`).
#
# Reopens Moonproof, Moonproof::Chain, and Moonproof::Contract so Ruby users
# get native Ruby value coercion, block-scoped `batch` / `with_snapshot`, and
# clean keyword arguments while keeping all generated symbols available.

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
        RuntimeValue::BOOL.new(value)
      when Integer
        RuntimeValue::INT.new(value.to_s)
      when String
        if value.encoding == Encoding::ASCII_8BIT
          RuntimeValue::BYTES.new(value)
        else
          RuntimeValue::STR.new(value)
        end
      when Array
        RuntimeValue::ARRAY.new(value.map { |v| to_runtime_value(v) })
      when Hash
        RuntimeValue::OBJECT.new(
          value.map { |k, v| RuntimeValueEntry.new(key: k.to_s, value: to_runtime_value(v)) }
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

    def balance(holder, token: nil)
      balance_sync(resolve_holder(holder), token).to_i
    end

    def now
      now_sync
    end

    def advance(seconds)
      advance_sync(seconds)
    end

    def snapshot
      snapshot_sync
    end

    def revert(snapshot_id)
      revert_sync(snapshot_id)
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
      when Account then HolderRef::USER.new(target.user_address_hex)
      when String then holder_for_account(target)
      else raise TypeError, "unsupported holder: #{target.class}"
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
  class WitnessMap
    include Witnesses

    def initialize(handlers = {})
      @handlers = handlers.transform_keys(&:to_s)
    end

    def on(name, &block)
      @handlers[name.to_s] = block
      self
    end

    def invoke(witness_name, args, private_state)
      handler = @handlers[witness_name]
      raise ContractRuntimeError::Runtime.new("unexpected witness `#{witness_name}`") unless handler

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
    def state = @contract.state
    def private_state = @contract.private_state
    def public_state = @contract.public_state
  end
end
