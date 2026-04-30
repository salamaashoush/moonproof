//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/unproven-call-tx.ts`.
//!
//! Runs a circuit via [`ContractExecutable::execute_circuit`], builds
//! a [`ContractCallPrototype`], wraps it in a
//! [`Transaction`](midnight_ledger::structure::Transaction), and
//! returns everything the submit pipeline needs as a single
//! [`UnsubmittedCallTxData`] bundle.
//!
//! # Two entry points (mirroring TS)
//!
//! - [`create_unproven_call_tx`] — high-level entry. Fetches current
//!   contract state + optional private state from the providers,
//!   then delegates to [`create_unproven_call_tx_from_initial_states`].
//! - [`create_unproven_call_tx_from_initial_states`] — takes the
//!   already-fetched states directly. Useful for scoped
//!   transactions where the caller has cached states from a prior
//!   call in the same scope.

use std::collections::HashMap;

use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::time::Timestamp;
use midnight_ledger::structure::Transaction;
use midnight_onchain_runtime::state::ContractState;
use midnight_serialize::tagged_serialize;
use midnight_storage::db::InMemoryDB;
use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, ContractsError, Result};
use crate::executable::CircuitCallContext;
use crate::fee_balancing::{apply_fee_balancing, FeeBalancingConfig};
use crate::get_states::{get_public_states, get_states};
use crate::ir::witnesses::Witnesses;
use crate::ir_executable::IrExecutable;
use crate::providers::ContractProviders;
use crate::tx_model::{UnsubmittedCallTxData, UnsubmittedTxData};
use crate::types::{
    CallResult, CallResultPrivate, CallResultPublic, CircuitId, CoinPublicKey, EncPublicKey,
    PrivateStateId,
};
use crate::utils::ledger_utils::{build_contract_call_prototype, ContractCallPrototypeInputs};
use crate::utils::zswap_utils::{
    create_encryption_public_key_resolver, zswap_state_to_new_coins, zswap_state_to_offer,
};

/// Type alias for a wallet-side shielded input the runtime accepts in
/// [`UnprovenCallTxOptions::extra_zswap_user_inputs`]. Re-exported at
/// the crate root as `moonproof_runtime::RuntimeShieldedInput` so
/// callers can plumb the value without taking a direct dependency on
/// `midnight-zswap`.
pub type RuntimeShieldedInput = midnight_zswap::Input<
    midnight_transient_crypto::proofs::ProofPreimage,
    midnight_storage::db::InMemoryDB,
>;

/// Configuration for building an unproven call transaction.
pub struct UnprovenCallTxOptions {
    /// Contract address the call targets.
    pub contract_address: midnight_coin_structure::contract::ContractAddress,
    /// Circuit id to invoke.
    pub circuit_id: CircuitId,
    /// Circuit arguments as a JSON [`serde_json::Value`] matching the
    /// IR's argument signature. `Value::Null` for no-arg circuits.
    pub args: serde_json::Value,
    /// If `Some`, the call is private-state-aware: the circuit runs
    /// against whatever private state is stored under this id, and
    /// [`submit_call_tx`](crate::submit_call_tx) will persist the
    /// next-private-state on success.
    pub private_state_id: Option<PrivateStateId>,
    /// Initial private state override — used when the caller wants
    /// to run the circuit against a specific state without touching
    /// the provider store. `None` → load from
    /// `private_state_id` via the provider (requires
    /// `private_state_id = Some`).
    pub initial_private_state: Option<serde_json::Value>,
    /// Network id the transaction targets.
    pub network_id: String,
    /// "Now" timestamp — TTL is derived as `current_time + 1h` to
    /// match TS `ttlOneHour()`. Must be chain-derived.
    pub current_time: Timestamp,
    /// Optional dust-fee balancing. Mirrors the deploy-side
    /// [`crate::unproven_deploy_tx::UnprovenDeployTxOptions::fee_balancing`]
    /// option — merges a dust-balancing intent into the unproven call
    /// tx at the preimage stage so `ProofProvider::prove_tx` covers
    /// the circuit call + the dust spend in one pass.
    pub fee_balancing: Option<FeeBalancingConfig>,
    /// Optional extra `(CoinPublicKey, EncPublicKey)` mappings — fed
    /// into the [`zswap_state_to_offer`] resolver so circuits that
    /// emit shielded outputs to recipients other than the calling
    /// wallet can encrypt them. Mirrors TS
    /// `additionalCoinEncPublicKeyMappings`.
    ///
    /// The wallet's own `(coin_public_key, encryption_public_key)`
    /// binding always takes precedence over any mapping in this map
    /// (issue #745) — the resolver intentionally short-circuits the
    /// self-lookup before consulting `additional`.
    pub additional_coin_enc_public_key_mappings: Option<HashMap<CoinPublicKey, EncPublicKey>>,
    /// Wallet-side shielded inputs to splice into the call's offer
    /// after the contract-side translator runs. Compact's
    /// `receiveShielded(coin)` only emits an `Output(Contract(self))`
    /// — when a wallet calls a deposit-style circuit with one of its
    /// own coins it must build the matching `Input` from
    /// [`midnight_zswap::local::State::spend`] (which produces a
    /// user-owned `Input::new_from_secret_key` with the merkle proof
    /// already attached) and pass it here so the offer balances. The
    /// runtime calls [`midnight_zswap::Offer::new`] with the merged
    /// input list; segments / binding randomness fall out of the
    /// canonical assembly.
    pub extra_zswap_user_inputs: Vec<RuntimeShieldedInput>,
}

impl Default for UnprovenCallTxOptions {
    fn default() -> Self {
        Self {
            contract_address: midnight_coin_structure::contract::ContractAddress(
                midnight_base_crypto::hash::HashOutput([0u8; 32]),
            ),
            circuit_id: CircuitId::default(),
            args: serde_json::Value::Null,
            private_state_id: None,
            initial_private_state: None,
            network_id: String::new(),
            current_time: Timestamp::from_secs(0),
            fee_balancing: None,
            additional_coin_enc_public_key_mappings: None,
            extra_zswap_user_inputs: Vec::new(),
        }
    }
}

/// Explicit "states fetched ahead of time" bundle — used by the
/// lower-level entry point. Port of TS
/// `CallOptionsWithProviderDataDependencies<C, PCK>`.
pub struct InitialStates<PS> {
    pub contract_state: ContractState<InMemoryDB>,
    /// Private state to run the circuit against. Use the zero value
    /// (`()` for stateless contracts) when there's no private state.
    pub initial_private_state: PS,
    /// Tagged-serialized zswap chain state + ledger parameters —
    /// passed through to future port slices that need them (e.g. the
    /// full `zswap_state_to_offer` translator). For the counter-
    /// style no-zswap-coin circuits, these aren't consulted.
    pub zswap_chain_state_bytes: Vec<u8>,
    pub ledger_parameters_bytes: Vec<u8>,
}

/// Build an unproven call tx from already-fetched initial states.
/// Port of TS `createUnprovenCallTxFromInitialStates`.
///
/// # Errors
///
/// - [`ContractRuntimeError::Provider`] if the requested circuit id
///   isn't declared on the executable (matches TS
///   `assertDefined(..., "Circuit '...' is undefined")`).
/// - Any error from `execute_circuit`,
///   `build_contract_call_prototype`, or serialization.
pub async fn create_unproven_call_tx_from_initial_states<W, R>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    initial: InitialStates<serde_json::Value>,
    options: UnprovenCallTxOptions,
    coin_public_key: CoinPublicKey,
    encryption_public_key: EncPublicKey,
) -> Result<UnsubmittedCallTxData<serde_json::Value, serde_json::Value>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
{
    // Validate the circuit exists on the executable.
    let declared = executable.provable_circuit_ids();
    if !declared.iter().any(|c| c == &options.circuit_id) {
        return Err(ContractRuntimeError::Provider {
            provider: "unproven_call_tx",
            message: format!(
                "Circuit '{}' is undefined — declared circuits: {}",
                options.circuit_id.as_str(),
                declared
                    .iter()
                    .map(|c| c.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }

    // Clone the initial contract state before handing it to the
    // circuit — we need it later to populate the
    // `ContractCallPrototype::op` field.
    let initial_contract_state = initial.contract_state.clone();

    // (1) Run the circuit — this drives the real onchain-runtime VM.
    let ctx = CircuitCallContext {
        contract_address: options.contract_address,
        contract_state: initial.contract_state,
        private_state: initial.initial_private_state,
        ledger_parameters: midnight_ledger::structure::INITIAL_PARAMETERS.clone(),
        coin_public_key,
        tblock: options.current_time,
    };
    let exec = executable
        .execute_circuit(options.circuit_id.as_str(), ctx, options.args)
        .await?;

    // (2) Build the ContractCallPrototype. Clone the fields we'll
    // also need in the returned CallResult below — the prototype
    // consumes `input`, `output`, and `private_transcript_outputs`
    // by value.
    let input_for_result = exec.input.clone();
    let output_for_result = exec.output.clone();
    let priv_outputs_for_result = exec.private_transcript_outputs.clone();
    let public_transcript_for_result = exec.public_transcript.clone();
    // `build_contract_call_prototype` partitions the gather-mode
    // transcript into guaranteed + fallible halves internally via
    // [`partition_transcripts`] — counter-style circuits with no
    // `Op::Ckpt` land entirely in the guaranteed half.
    let inputs = ContractCallPrototypeInputs {
        contract_address: options.contract_address,
        circuit_id: options.circuit_id.clone(),
        initial_contract_state,
        input: exec.input,
        output: exec.output,
        public_transcript_ops: exec.public_transcript,
        private_transcript_outputs: exec.private_transcript_outputs,
        communication_commitment_rand: rng.r#gen(),
        popeq_read_results: exec.popeq_read_results,
    };
    let prototype = build_contract_call_prototype(inputs)?;

    // (3) Build the Intent via the ledger helper.
    let intents = crate::utils::ledger_utils::one_intent_at_segment_one(
        rng,
        vec![prototype],
        Vec::new(),
        Vec::new(),
        options.current_time,
    );
    let network_id = options.network_id.clone();

    // (4) Translate the circuit's compact-runtime zswap state into a
    // ledger-typed `Offer<ProofPreimage>` if the circuit emitted any
    // shielded coins. For the counter-style "no zswap" circuits this
    // returns `None` and the resulting tx has no offer attached;
    // for mint / shielded-map circuits we get a real offer with
    // outputs (and possibly inputs / transients) that lives in the
    // tx's `guaranteed_coins` slot at segment 0.
    let resolver = create_encryption_public_key_resolver(
        coin_public_key,
        encryption_public_key,
        options.additional_coin_enc_public_key_mappings.clone(),
    );

    // Contract-input anchoring: when the circuit produced
    // `inputs` (e.g. a vault's withdraw circuit spending a
    // contract-owned shielded coin), `zswap_state_to_offer` needs
    // to look those inputs up in the on-chain `ZswapChainState`'s
    // commitment tree to build their merkle proofs. The chain
    // state bytes already flow through `get_public_states` →
    // `InitialStates::zswap_chain_state_bytes`; deserialize them
    // and construct a `ContractInputContext` only when there's at
    // least one input to anchor (avoids spending CPU on contracts
    // that only emit outputs).
    //
    // For circuits with co-located inputs/outputs (transients,
    // produced by the same execution that consumes them), the
    // chain-state lookup is unnecessary — `zswap_state_to_offer`
    // detects the match and routes through the transient path
    // before consulting the context. So passing the context
    // unconditionally would also work, just slightly wastefully.
    let zswap_chain_state_for_inputs: Option<midnight_zswap::ledger::State<InMemoryDB>> =
        if !exec.next_zswap_local_state.inputs.is_empty()
            && !initial.zswap_chain_state_bytes.is_empty()
        {
            let mut cursor = initial.zswap_chain_state_bytes.as_slice();
            Some(
                midnight_serialize::tagged_deserialize(&mut cursor).map_err(|e| {
                    ContractRuntimeError::Deserialize {
                        context: "unproven_call_tx::tagged_deserialize(ZswapChainState)",
                        source: e,
                    }
                })?,
            )
        } else {
            None
        };
    let contract_input_ctx = zswap_chain_state_for_inputs.as_ref().map(|st| {
        crate::utils::zswap_utils::ContractInputContext {
            contract_address: options.contract_address,
            zswap_chain_state: st,
        }
    });
    let mut offer = zswap_state_to_offer(
        rng,
        &exec.next_zswap_local_state,
        &resolver,
        contract_input_ctx,
    )?;

    // Splice in caller-supplied wallet-side shielded inputs. Compact's
    // `receiveShielded(coin)` only emits an `Output(Contract(self))`
    // — when a wallet calls a deposit-style circuit with one of its
    // own coins, the caller must build the matching `Input` via
    // `midnight_zswap::local::State::spend` (which returns a user-
    // owned `Input::new_from_secret_key` carrying its merkle proof)
    // and pass it through `extra_zswap_user_inputs` so the offer
    // balances. The merge happens after `zswap_state_to_offer` so it
    // can't accidentally promote an extra into a transient against a
    // co-located contract output.
    if !options.extra_zswap_user_inputs.is_empty() {
        let (existing_inputs, outputs, transients) = match offer.take() {
            Some(o) => (
                o.inputs.iter_deref().cloned().collect::<Vec<_>>(),
                o.outputs.iter_deref().cloned().collect::<Vec<_>>(),
                o.transient.iter_deref().cloned().collect::<Vec<_>>(),
            ),
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        let mut all_inputs = existing_inputs;
        all_inputs.extend(options.extra_zswap_user_inputs.into_iter());
        offer = midnight_zswap::Offer::new(all_inputs, outputs, transients);
        if offer.is_none() {
            return Err(ContractRuntimeError::Provider {
                provider: "unproven_call_tx::splice_extra_inputs",
                message: "Offer::new returned None after splicing \
                          extra_zswap_user_inputs — inputs vec went \
                          empty unexpectedly"
                    .to_owned(),
            });
        }
    }

    // Wrap the intents (and offer, if any) into a Transaction. We use
    // `Transaction::new` directly so the offer can be threaded into
    // `guaranteed_coins`; for the no-offer case `from_intents` would
    // also work, but `new` is the unified constructor. The library
    // forcibly retargets the offer to segment
    // [`crate::utils::zswap_utils::DEFAULT_SEGMENT_NUMBER`] (0) to
    // match TS's call-tx pipeline behavior.
    let tx: Transaction<
        midnight_base_crypto::signatures::Signature,
        midnight_ledger::structure::ProofPreimageMarker,
        midnight_transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = Transaction::new(
        network_id.clone(),
        intents,
        offer,
        midnight_storage::storage::HashMap::new(),
    );

    // Optional dust-fee balancing — see docstring on
    // [`UnprovenCallTxOptions::fee_balancing`] for why this happens
    // before serialization (and before `prove_tx`). `None` skips
    // balancing; live-harness callers supply a config.
    let tx = if let Some(ref config) = options.fee_balancing {
        apply_fee_balancing(rng, tx, config, &network_id)?
    } else {
        tx
    };

    let mut unproven_tx_bytes = Vec::with_capacity(4096);
    tagged_serialize(&tx, &mut unproven_tx_bytes).map_err(|e| ContractRuntimeError::Serialize {
        context: "unproven_call_tx::tagged_serialize",
        source: e,
    })?;

    // (5) `new_coins`: the subset of the circuit's emitted outputs
    // that are addressed to the calling wallet's coin public key.
    // The wallet uses this list to start watching for the produced
    // coins on the next sync — the indexer's
    // `shieldedTransactions` stream surfaces them once the tx lands.
    let new_coins = zswap_state_to_new_coins(&coin_public_key, &exec.next_zswap_local_state);

    Ok(UnsubmittedCallTxData {
        result: CallResult {
            public: CallResultPublic {
                next_contract_state: exec.next_contract_state,
                public_transcript: public_transcript_for_result,
                partitioned_transcript: (None, None),
            },
            private: CallResultPrivate {
                input: input_for_result,
                output: output_for_result,
                private_transcript_outputs: priv_outputs_for_result,
                result: exec.result,
                next_private_state: exec.next_private_state,
                next_zswap_local_state: exec.next_zswap_local_state,
            },
        },
        tx: UnsubmittedTxData {
            unproven_tx_bytes,
            new_coins,
        },
    })
}

/// High-level entry — fetches the current on-chain states via the
/// providers bundle, then delegates to
/// [`create_unproven_call_tx_from_initial_states`]. Port of TS
/// `createUnprovenCallTx`.
///
/// # Errors
///
/// - [`ContractsError::IncompleteCallTxPrivateStateConfig`] if
///   `private_state_id` is supplied but the private-state provider
///   path doesn't know what to do with it (currently collapses when
///   every runtime has a private-state provider, but preserved for
///   TS-parity and future variants where the provider may be
///   optional).
/// - Any error from state fetching or from the inner function.
pub async fn create_unproven_call_tx<W, R>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    providers: &ContractProviders,
    options: UnprovenCallTxOptions,
) -> Result<UnsubmittedCallTxData<serde_json::Value, serde_json::Value>>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
{
    let coin_pk = providers.wallet.coin_public_key();
    let enc_pk = providers.wallet.encryption_public_key();

    // Scope the private-state provider to this contract address
    // first — matches TS `providers.privateStateProvider.setContractAddress(...)`.
    providers
        .private_state
        .set_contract_address(&options.contract_address)
        .await?;

    // Fetch current states. Two paths: with or without private state.
    let fetched_initial: InitialStates<serde_json::Value> = match &options.private_state_id {
        Some(psi) => {
            // Public + private path.
            let states = get_states(
                &providers.public_data,
                &providers.private_state,
                &options.contract_address,
                psi,
            )
            .await?;
            // The provider stores opaque bytes; the runtime can't
            // decode them into `serde_json::Value` without a
            // caller-supplied deserializer. For this slice, if the
            // caller passed `initial_private_state: Some(ps)`, use
            // that directly; otherwise error with a clear message —
            // matches the TS contract that a private-state-aware
            // call must have a loadable state.
            let ps =
                options
                    .initial_private_state
                    .ok_or_else(|| ContractRuntimeError::Provider {
                        provider: "unproven_call_tx",
                        message: "private_state_id was set but initial_private_state was None — \
                              callers must supply the typed initial private state alongside \
                              the id; opaque-bytes→typed-state deserialization is a TS-side \
                              concern"
                            .to_owned(),
                    })?;
            let _ = states.private_state; // bytes form, not used here
            InitialStates {
                contract_state: states.contract_state,
                initial_private_state: ps,
                zswap_chain_state_bytes: states.zswap_chain_state_bytes,
                ledger_parameters_bytes: states.ledger_parameters_bytes,
            }
        }
        None => {
            // Public-only path.
            let pub_states =
                get_public_states(&providers.public_data, &options.contract_address).await?;
            // Private state slot is the caller's supplied value, or
            // — if they didn't supply one — we require `serde_json::Value = ()`
            // by construction (stateless contracts). For non-stateless
            // contracts without a private-state-id AND without an
            // explicit initial state, we can't proceed.
            let ps = options
                .initial_private_state
                .ok_or(ContractRuntimeError::Contracts(
                    ContractsError::IncompleteCallTxPrivateStateConfig,
                ))?;
            InitialStates {
                contract_state: pub_states.contract_state,
                initial_private_state: ps,
                zswap_chain_state_bytes: pub_states.zswap_chain_state_bytes,
                ledger_parameters_bytes: pub_states.ledger_parameters_bytes,
            }
        }
    };

    // Move options into the inner call — we already consumed
    // `initial_private_state` above, so reconstruct a fresh options
    // value with `initial_private_state: None` to avoid moving twice.
    let inner_options = UnprovenCallTxOptions {
        initial_private_state: None,
        ..options
    };

    create_unproven_call_tx_from_initial_states(
        rng,
        executable,
        fetched_initial,
        inner_options,
        coin_pk,
        enc_pk,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::witnesses::NoWitnesses;
    use crate::ir_executable::IrExecutable;
    use crate::test_helpers::counter_ir_executable;
    use rand::rngs::StdRng;
    use rand::SeedableRng;
    use serde_json::Value;

    async fn counter_executable_and_state() -> (
        IrExecutable<NoWitnesses>,
        midnight_onchain_runtime::state::ContractState<InMemoryDB>,
    ) {
        let executable = counter_ir_executable().await;
        let ctor = crate::executable::ConstructorContext {
            initial_private_state: Value::Null,
            initial_zswap_local_state: crate::utils::zswap_utils::CompactZswapLocalState::empty(
                CoinPublicKey([0u8; 32]),
            ),
            coin_public_key: CoinPublicKey([0u8; 32]),
            signing_key: midnight_base_crypto::signatures::SigningKey::from_bytes(&[0x11u8; 32])
                .unwrap(),
        };
        let init = executable.initialize(ctor, Value::Null).await.unwrap();
        (executable, init.initial_contract_state)
    }

    fn dummy_address() -> midnight_coin_structure::contract::ContractAddress {
        midnight_coin_structure::contract::ContractAddress(midnight_base_crypto::hash::HashOutput(
            [0x33u8; 32],
        ))
    }

    /// ports: unproven-call-tx.test.ts::createUnprovenCallTxFromInitialStates::should create unproven call tx from initial states without private state
    #[tokio::test]
    async fn build_unproven_call_tx_for_counter_increment() {
        let (executable, state) = counter_executable_and_state().await;
        let initial = InitialStates::<Value> {
            contract_state: state,
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: Vec::new(),
        };
        let options = UnprovenCallTxOptions {
            contract_address: dummy_address(),
            circuit_id: CircuitId::new("increment"),
            network_id: "local-test".to_owned(),
            ..UnprovenCallTxOptions::default()
        };
        let mut rng = StdRng::seed_from_u64(0xFEED);
        let data = create_unproven_call_tx_from_initial_states(
            &mut rng,
            &executable,
            initial,
            options,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
        )
        .await
        .expect("call tx build should succeed");

        assert!(!data.tx.unproven_tx_bytes.is_empty());
        assert!(data.tx.new_coins.is_empty());
        let mut next_bytes = Vec::new();
        midnight_serialize::tagged_serialize(
            &data.result.public.next_contract_state,
            &mut next_bytes,
        )
        .unwrap();
        assert!(next_bytes.len() > 16);
    }

    /// ports: unproven-call-tx.test.ts::createUnprovenCallTxFromInitialStates::should fail when circuit fails at runtime
    #[tokio::test]
    async fn unknown_circuit_id_is_rejected_with_provider_error() {
        let (executable, state) = counter_executable_and_state().await;
        let initial = InitialStates::<Value> {
            contract_state: state,
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: Vec::new(),
        };
        let options = UnprovenCallTxOptions {
            contract_address: dummy_address(),
            circuit_id: CircuitId::new("nonexistent"),
            network_id: "local-test".to_owned(),
            ..UnprovenCallTxOptions::default()
        };
        let mut rng = StdRng::seed_from_u64(1);
        let err = create_unproven_call_tx_from_initial_states(
            &mut rng,
            &executable,
            initial,
            options,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
        )
        .await
        .unwrap_err();
        assert!(format!("{err}").contains("nonexistent"));
    }

    /// ports: unproven-call-tx.test.ts::createUnprovenCallTx::should create unproven call tx without private state provider
    #[tokio::test]
    async fn serialized_call_tx_roundtrips_through_tagged_deserialize() {
        let (executable, state) = counter_executable_and_state().await;
        let initial = InitialStates::<Value> {
            contract_state: state,
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: Vec::new(),
        };
        let options = UnprovenCallTxOptions {
            contract_address: dummy_address(),
            circuit_id: CircuitId::new("increment"),
            network_id: "local-test".to_owned(),
            ..UnprovenCallTxOptions::default()
        };
        let mut rng = StdRng::seed_from_u64(2);
        let data = create_unproven_call_tx_from_initial_states(
            &mut rng,
            &executable,
            initial,
            options,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
        )
        .await
        .unwrap();

        let _tx: Transaction<
            midnight_base_crypto::signatures::Signature,
            midnight_ledger::structure::ProofPreimageMarker,
            midnight_transient_crypto::commitment::PedersenRandomness,
            InMemoryDB,
        > = midnight_serialize::tagged_deserialize(&mut data.tx.unproven_tx_bytes.as_slice())
            .expect("unproven call tx bytes must tagged_deserialize");
    }

    /// `extra_zswap_user_inputs` lands on the resulting transaction's
    /// `guaranteed_coins.inputs` — the splice runs after
    /// [`zswap_state_to_offer`] so a wallet-side `Input` from
    /// [`midnight_zswap::local::State::spend`] flows through into the
    /// final offer regardless of whether the contract's own
    /// translator returned `None` (counter-style stateless circuit)
    /// or a populated offer.
    #[tokio::test]
    async fn extra_zswap_user_inputs_appear_in_serialized_offer() {
        use midnight_coin_structure::coin::{Info as CoinInfo, Nonce, ShieldedTokenType};
        use midnight_storage::db::InMemoryDB as MemDb;
        use midnight_zswap::keys::{SecretKeys as ZswapSecretKeys, Seed as ZswapSeed};
        use midnight_zswap::local::State as ZswapLocalState;

        // Build a fake wallet: ZswapSecretKeys from a deterministic
        // seed + an inserted CoinInfo so the local merkle tree has
        // an entry to spend.
        let seed = ZswapSeed::from([0x42u8; 32]);
        let zswap_keys = ZswapSecretKeys::from(seed);
        let coin = CoinInfo {
            nonce: Nonce(midnight_base_crypto::hash::HashOutput([0xAB; 32])),
            type_: ShieldedTokenType(midnight_base_crypto::hash::HashOutput([0u8; 32])),
            value: 1_000,
        };
        let local: ZswapLocalState<MemDb> = ZswapLocalState::new();
        let local = local
            .insert_coin(&zswap_keys, coin)
            .expect("insert_coin into empty merkle tree");

        let qcoin = local
            .coins
            .iter()
            .next()
            .map(|(_, q)| *q)
            .expect("inserted coin must be tracked in coins");

        let mut rng_input = StdRng::seed_from_u64(0xABCD_EF01);
        let (_next_state, input) = local
            .spend(&mut rng_input, &zswap_keys, &qcoin, Some(0))
            .expect("State::spend must produce a user-owned Input");

        let (executable, state) = counter_executable_and_state().await;
        let initial = InitialStates::<Value> {
            contract_state: state,
            initial_private_state: Value::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: Vec::new(),
        };
        let options = UnprovenCallTxOptions {
            contract_address: dummy_address(),
            circuit_id: CircuitId::new("increment"),
            network_id: "local-test".to_owned(),
            extra_zswap_user_inputs: vec![input],
            ..UnprovenCallTxOptions::default()
        };
        let mut rng = StdRng::seed_from_u64(0xDEAD_BEEF);
        let data = create_unproven_call_tx_from_initial_states(
            &mut rng,
            &executable,
            initial,
            options,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
        )
        .await
        .expect("counter+extras call tx build should succeed");

        let tx: Transaction<
            midnight_base_crypto::signatures::Signature,
            midnight_ledger::structure::ProofPreimageMarker,
            midnight_transient_crypto::commitment::PedersenRandomness,
            InMemoryDB,
        > = midnight_serialize::tagged_deserialize(&mut data.tx.unproven_tx_bytes.as_slice())
            .expect("counter+extras tx must round-trip");
        let standard = match &tx {
            midnight_ledger::structure::Transaction::Standard(stx) => stx,
            midnight_ledger::structure::Transaction::ClaimRewards(_) => {
                panic!("counter+extras must produce a Standard transaction")
            }
        };
        let offer = standard
            .guaranteed_coins
            .as_ref()
            .expect("extras splice must yield a guaranteed_coins offer");
        assert_eq!(
            offer.inputs.len(),
            1,
            "the single extra wallet-side Input must land in guaranteed_coins.inputs"
        );
        assert_eq!(
            offer.outputs.len(),
            0,
            "counter doesn't emit shielded outputs"
        );
        assert_eq!(
            offer.transient.len(),
            0,
            "no co-located output, no transient promotion"
        );
    }
}
