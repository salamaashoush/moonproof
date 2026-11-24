//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/unproven-call-tx.ts`.
//!
//! Runs a circuit via [`ContractExecutable::execute_circuit`], builds
//! a [`ContractCallPrototype`], wraps it in a
//! [`Transaction`](moonproof_ledger::ledger::structure::Transaction), and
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

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::ledger::structure::{LedgerParameters, Transaction};
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::storage::db::InMemoryDB;
use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, ContractsError, Result};
use moonproof_runtime::executable::CircuitCallContext;
use moonproof_runtime_ir::RuntimeValue;
use crate::fee_balancing::{apply_fee_balancing, FeeBalancingConfig};
use crate::chain_state::{query_public_at, query_with_private_state_at};
use crate::cross_contract::{CalleeResolver, ChainCallees};
use moonproof_runtime::ir::witnesses::Witnesses;
use moonproof_runtime::ir_executable::IrExecutable;
use crate::providers::{
    HasContractModules, HasPrivateState, HasPublicData, HasWallet, PrivateStateProvider,
    PublicDataProvider, WalletProvider,
};
use crate::tx_model::{UnsubmittedCallTxData, UnsubmittedTxData};
use crate::types::{
    BlockHash, CallEvent, CallResult, CallResultPrivate, CallResultPublic, CircuitId,
    CoinPublicKey, ContractStateQueryAt, EncPublicKey, PrivateStateId,
};
use crate::utils::ledger_utils::{build_contract_call_prototypes, ContractCallParts};
use moonproof_runtime::CalleeCall;
use crate::utils::zswap_utils::{
    create_encryption_public_key_resolver, zswap_state_to_new_coins, zswap_state_to_offer,
};

/// Configuration for [`submit_call_tx`](crate::submit_call_tx) and
/// the lower-level [`create_unproven_call_tx`] /
/// [`create_unproven_call_tx_from_initial_states`] entry points.
///
/// The high-level [`Contract::call`](crate::contract::Contract::call)
/// path takes a [`CallOptions`](crate::tx_interfaces::CallOptions)
/// instead — it bundles the per-call subset that doesn't need to
/// repeat `contract_address`, `circuit_id`, or `args` (those come
/// from the bound dispatcher).
pub struct BuildCallOptions {
    /// Contract address the call targets.
    pub contract_address: moonproof_ledger::coin_structure::contract::ContractAddress,
    /// Circuit id to invoke.
    pub circuit_id: CircuitId,
    /// Circuit arguments matching the IR's argument signature.
    /// [`RuntimeValue::Null`] for no-arg circuits.
    pub args: RuntimeValue,
    /// If `Some`, the call is private-state-aware: the circuit runs
    /// against whatever private state is stored under this id, and
    /// [`submit_call_tx`](crate::submit_call_tx) will persist the
    /// next-private-state on success.
    pub private_state_id: Option<PrivateStateId>,
    /// Initial private state override — used when the caller wants
    /// to run the circuit against a specific state without touching
    /// the provider store. `None` → load from `private_state_id`
    /// via the provider (requires `private_state_id = Some`).
    pub initial_private_state: Option<RuntimeValue>,
    /// Network id the transaction targets.
    pub network_id: String,
    /// Chain-tip timestamp. TTL is derived as `current_time + 1h`.
    /// Must be chain-derived.
    pub current_time: Timestamp,
    /// Optional dust-fee balancing. Mirrors the deploy-side
    /// [`crate::DeployOptions::fee_balancing`] — merges a
    /// dust-balancing intent into the unproven call tx at the
    /// preimage stage so `ProofProvider::prove_tx` covers the
    /// circuit call + the dust spend in one pass.
    pub fee_balancing: Option<FeeBalancingConfig>,
    /// Optional extra `(CoinPublicKey, EncPublicKey)` mappings — fed
    /// into the [`zswap_state_to_offer`] resolver so circuits that
    /// emit shielded outputs to recipients other than the calling
    /// wallet can encrypt them.
    ///
    /// The wallet's own `(coin_public_key, encryption_public_key)`
    /// binding always takes precedence over any mapping in this map
    /// (issue #745) — the resolver intentionally short-circuits the
    /// self-lookup before consulting `additional`.
    pub additional_coin_enc_public_key_mappings: Option<HashMap<CoinPublicKey, EncPublicKey>>,
    /// Serializer for the circuit's next-private-state. Needed for
    /// private-state-aware contracts so the call tx can persist the
    /// post-call state on `SucceedEntirely`. `None` skips persistence
    /// (matches "only persist when both id and provider are present").
    /// Consumed by the submit pipeline; ignored at the unproven-tx
    /// build stage.
    pub serialize_next_private_state:
        Option<crate::submit_call_tx::PrivateStateSerializer>,
    /// Optional pre-submit hook — typically populated with the
    /// wallet-side shielded balancer
    /// (`moonproof_wallet::shielded::balance_contract_call_tx`) that
    /// closes the imbalance left by Compact's `receiveShielded(coin)`.
    /// Consumed by the submit pipeline; ignored at the unproven-tx
    /// build stage.
    pub pre_submit: Option<crate::submit_call_tx::PreSubmitTxHook>,
}

impl Default for BuildCallOptions {
    fn default() -> Self {
        Self {
            contract_address: moonproof_ledger::coin_structure::contract::ContractAddress(
                moonproof_ledger::base_crypto::hash::HashOutput([0u8; 32]),
            ),
            circuit_id: CircuitId::default(),
            args: RuntimeValue::Null,
            private_state_id: None,
            initial_private_state: None,
            network_id: String::new(),
            current_time: Timestamp::from_secs(0),
            fee_balancing: None,
            additional_coin_enc_public_key_mappings: None,
            serialize_next_private_state: None,
            pre_submit: None,
        }
    }
}

/// Explicit "states fetched ahead of time" bundle — used by the
/// lower-level entry point.
pub struct InitialStates {
    pub contract_state: ContractState<InMemoryDB>,
    /// Private state to run the circuit against. Use [`RuntimeValue::Null`]
    /// for stateless contracts.
    pub initial_private_state: RuntimeValue,
    /// Tagged-serialized zswap chain state, passed through to the
    /// `zswap_state_to_offer` translator. For the counter-style
    /// no-zswap-coin circuits it isn't consulted.
    pub zswap_chain_state_bytes: Vec<u8>,
    /// Tagged-serialized ledger parameters of the block the call is
    /// built against. Required: the circuit runs and its transcript is
    /// priced against them.
    pub ledger_parameters_bytes: Vec<u8>,
}

/// Build an unproven call tx from already-fetched initial states.
/// Port of TS `createUnprovenCallTxFromInitialStates`.
///
/// `callees` binds the contracts the circuit calls (TS `crossContract`).
/// With it the transaction carries one call per call in the tree, each
/// callee claimed by its caller; without it a circuit that calls another
/// contract fails.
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
    initial: InitialStates,
    options: BuildCallOptions,
    coin_public_key: CoinPublicKey,
    encryption_public_key: EncPublicKey,
    callees: Option<&dyn CalleeResolver>,
) -> Result<UnsubmittedCallTxData>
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
                    .map(moonproof_runtime::CircuitId::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        });
    }

    let ledger_parameters: LedgerParameters =
        tagged_deserialize(&mut initial.ledger_parameters_bytes.as_slice()).map_err(|source| {
            ContractRuntimeError::Deserialize {
                context: "ledger parameters of the block the call is built against",
                source,
            }
        })?;

    // Clone the initial contract state before handing it to the
    // circuit — we need it later to populate the
    // `ContractCallPrototype::op` field.
    let initial_contract_state = initial.contract_state.clone();

    // (1) Run the circuit — this drives the real onchain-runtime VM —
    // and every call it makes.
    let ctx = CircuitCallContext {
        contract_address: options.contract_address,
        contract_state: initial.contract_state,
        private_state: initial.initial_private_state,
        ledger_parameters: ledger_parameters.clone(),
        coin_public_key,
        tblock: options.current_time,
    };
    let (exec, callee_calls, callee_chain_states) = match callees {
        None => (
            executable
                .execute_circuit(options.circuit_id.as_str(), ctx, options.args)
                .await?,
            Vec::new(),
            HashMap::new(),
        ),
        Some(resolver) => {
            let (tree, chain_states) = crate::cross_contract::execute_call_tree(
                rng,
                executable,
                options.circuit_id.as_str(),
                ctx,
                options.args,
                resolver,
            )
            .await?;
            (tree.root, tree.callees, chain_states)
        }
    };

    // (2) Build one ContractCallPrototype per call, callees first in
    // the order they returned and the root last, as midnight-js 5
    // orders them. A callee reuses the randomness its caller committed
    // to it with; the root, no one's callee, samples its own.
    let input_for_result = exec.input.clone();
    let output_for_result = exec.output.clone();
    let priv_outputs_for_result = exec.private_transcript_outputs.clone();
    let public_transcript_for_result = exec.public_transcript.clone();
    let mut calls: Vec<ContractCallParts> = callee_calls
        .iter()
        .map(|call| ContractCallParts {
            contract_address: call.contract_address,
            circuit_id: CircuitId::new(call.circuit_id.clone()),
            initial_contract_state: call.initial_contract_state.clone(),
            caller: Some(call.caller),
            input: call.input.clone(),
            output: call.output.clone(),
            public_transcript_ops: call.public_transcript.clone(),
            private_transcript_outputs: call.private_transcript_outputs.clone(),
            communication_commitment_rand: call.communication_commitment_rand,
            popeq_read_results: call.popeq_read_results.clone(),
        })
        .collect();
    calls.push(ContractCallParts {
        contract_address: options.contract_address,
        circuit_id: options.circuit_id.clone(),
        initial_contract_state,
        caller: None,
        input: exec.input,
        output: exec.output,
        public_transcript_ops: exec.public_transcript,
        private_transcript_outputs: exec.private_transcript_outputs,
        communication_commitment_rand: rng.r#gen(),
        popeq_read_results: exec.popeq_read_results,
    });
    // `Intent::add_call` places each call before the first call it
    // claims, so adding callees first leaves every caller ahead of its
    // callees, the order the ledger's sequencing check demands.
    let prototypes = build_contract_call_prototypes(calls, &ledger_parameters)?;

    // (3) Build the Intent via the ledger helper.
    let intents = crate::utils::ledger_utils::one_intent_at_segment_one(
        rng,
        prototypes,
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
    // state bytes already flow through `query_public` →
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
    let zswap_chain_state_for_inputs: Option<moonproof_ledger::zswap::ledger::State<InMemoryDB>> =
        if !exec.next_zswap_local_state.inputs.is_empty()
            && !initial.zswap_chain_state_bytes.is_empty()
        {
            let mut cursor = initial.zswap_chain_state_bytes.as_slice();
            Some(
                moonproof_ledger::serialize::tagged_deserialize(&mut cursor).map_err(|e| {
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
    // A callee's coins reach the offer too: a coin sent to a contract is
    // credited only if that contract claims it in the same transaction,
    // and a contract-owned input is bound to the contract that spent it.
    for call in latest_call_per_callee(&callee_calls) {
        let state = &call.zswap_local_state;
        if state.outputs.is_empty() && state.inputs.is_empty() {
            continue;
        }
        let chain_state: Option<moonproof_ledger::zswap::ledger::State<InMemoryDB>> =
            match callee_chain_states.get(&call.contract_address) {
                Some(bytes) if !state.inputs.is_empty() && !bytes.is_empty() => Some(
                    moonproof_ledger::serialize::tagged_deserialize(&mut bytes.as_slice())
                        .map_err(|e| ContractRuntimeError::Deserialize {
                            context: "unproven_call_tx::tagged_deserialize(callee ZswapChainState)",
                            source: e,
                        })?,
                ),
                _ => None,
            };
        let input_ctx =
            chain_state
                .as_ref()
                .map(|st| crate::utils::zswap_utils::ContractInputContext {
                    contract_address: call.contract_address,
                    zswap_chain_state: st,
                });
        let callee_offer = zswap_state_to_offer(rng, state, &resolver, input_ctx)?;
        offer = match (offer, callee_offer) {
            (Some(a), Some(b)) => {
                Some(a.merge(&b).map_err(|e| ContractRuntimeError::Provider {
                    provider: "unproven_call_tx",
                    message: format!("merging a callee's coins into the transaction: {e:?}"),
                })?)
            }
            (a, b) => a.or(b),
        };
    }

    // Wrap the intents (and contract-emitted offer, if any) into a
    // Transaction. The result is intentionally **unbalanced** when
    // the contract emitted an `Output(Contract(self))` without a
    // matching input (e.g. Compact's `receiveShielded(coin)`): the
    // wallet-side balancer at the [`WalletProvider::balance_tx`]
    // boundary picks coins, builds a balancing offer, and merges it
    // in.  Mirrors the canonical pipeline in
    // `midnight-wallet/packages/shielded-wallet/src/v1/Transacting.ts::
    // balanceTransaction` and `midnight-ledger/ledger/src/test_utilities
    // .rs::balance_tx`.
    let tx: Transaction<
        moonproof_ledger::signatures::Signature,
        moonproof_ledger::ledger::structure::ProofPreimageMarker,
        moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
        InMemoryDB,
    > = Transaction::new(
        network_id.clone(),
        intents,
        offer,
        moonproof_ledger::storage::storage::HashMap::new(),
    );

    // Optional dust-fee balancing — see docstring on
    // [`BuildCallOptions::fee_balancing`] for why this happens
    // before serialization (and before `prove_tx`). `None` skips
    // balancing; live-harness callers supply a config.
    let tx = if let Some(ref config) = options.fee_balancing {
        apply_fee_balancing(rng, tx, config, &network_id)?
    } else {
        tx
    };

    let unproven_tx = crate::tx_phase::UnprovenTx::new(tx);

    // (5) `new_coins`: the subset of the circuit's emitted outputs
    // that are addressed to the calling wallet's coin public key.
    // The wallet uses this list to start watching for the produced
    // coins on the next sync — the indexer's
    // `shieldedTransactions` stream surfaces them once the tx lands.
    let mut new_coins = zswap_state_to_new_coins(&coin_public_key, &exec.next_zswap_local_state);
    for call in latest_call_per_callee(&callee_calls) {
        new_coins.extend(zswap_state_to_new_coins(
            &coin_public_key,
            &call.zswap_local_state,
        ));
    }

    Ok(UnsubmittedCallTxData {
        result: CallResult {
            public: CallResultPublic {
                next_contract_state: exec.next_contract_state,
                public_transcript: public_transcript_for_result,
                partitioned_transcript: (None, None),
                events: exec
                    .emitted_events
                    .into_iter()
                    .map(|event| CallEvent {
                        contract_address: event.contract_address,
                        event,
                    })
                    .collect(),
            },
            private: CallResultPrivate {
                input: input_for_result,
                output: output_for_result,
                private_transcript_outputs: priv_outputs_for_result,
                result: exec.result,
                next_private_state: exec.next_private_state,
                next_zswap_local_state: exec.next_zswap_local_state,
            },
            callees: callee_calls,
        },
        tx: UnsubmittedTxData {
            unproven_tx,
            new_coins,
        },
    })
}

/// Each callee's last call: its zswap state accumulates across every
/// call to the same address, so the last one holds them all.
fn latest_call_per_callee(calls: &[CalleeCall]) -> Vec<&CalleeCall> {
    let mut seen = std::collections::HashSet::new();
    let mut latest: Vec<&CalleeCall> = calls
        .iter()
        .rev()
        .filter(|call| seen.insert(call.contract_address))
        .collect();
    latest.reverse();
    latest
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
pub async fn create_unproven_call_tx<W, R, C>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    providers: &C,
    options: BuildCallOptions,
) -> Result<UnsubmittedCallTxData>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
    C: HasWallet + HasPrivateState + HasPublicData + HasContractModules + ?Sized,
{
    let coin_pk = providers.wallet().coin_public_key();
    let enc_pk = providers.wallet().encryption_public_key();

    // Scope the private-state provider to this contract address
    // first — matches TS `providers.privateStateProvider.setContractAddress(...)`.
    providers
        .private_state()
        .set_contract_address(&options.contract_address)
        .await?;

    // With callees to resolve, every state in the tree is read at one
    // block: the latest when the call is built (midnight-js 5 pins the
    // same way).
    let pinned = match providers.contract_modules() {
        None => None,
        Some(_) => {
            let block = providers
                .public_data()
                .query_block(None)
                .await?
                .ok_or_else(|| {
                    ContractRuntimeError::NotFound(
                        "the indexer reports no block to read the call tree at".to_owned(),
                    )
                })?;
            Some(ContractStateQueryAt::BlockHash(BlockHash::new(block.hash)))
        }
    };

    // Fetch current states. Two paths: with or without private state.
    let fetched_initial: InitialStates = if let Some(psi) = &options.private_state_id {
        // Public + private path.
        let states = query_with_private_state_at(
            providers.public_data(),
            providers.private_state(),
            &options.contract_address,
            psi,
            pinned.clone(),
        )
        .await?;
        // The provider stores opaque bytes; deserialization back
        // into [`RuntimeValue`] is a caller-side concern. Use the
        // explicitly-supplied `initial_private_state` when set;
        // otherwise raise a clear error so the call doesn't
        // silently run against a stale or empty state.
        let ps =
            options
                .initial_private_state
                .ok_or_else(|| ContractRuntimeError::Provider {
                    provider: "unproven_call_tx",
                    message: "private_state_id was set but initial_private_state was None — \
                          callers must supply the typed initial private state alongside \
                          the id; opaque-bytes → typed-state deserialization is a \
                          caller-side concern"
                        .to_owned(),
                })?;
        let _ = states.private_state; // bytes form, not used here
        InitialStates {
            contract_state: states.contract_state,
            initial_private_state: ps,
            zswap_chain_state_bytes: states.zswap_chain_state_bytes,
            ledger_parameters_bytes: states.ledger_parameters_bytes,
        }
    } else {
        // Public-only path.
        let pub_states = query_public_at(
            providers.public_data(),
            &options.contract_address,
            pinned.clone(),
        )
        .await?;
        // Stateless contracts pass `RuntimeValue::Null`; stateful
        // contracts without a `private_state_id` must still
        // supply an explicit `initial_private_state`. Anything
        // else is ambiguous — fail fast.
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
    };

    // Move options into the inner call — we already consumed
    // `initial_private_state` above, so reconstruct a fresh options
    // value with `initial_private_state: None` to avoid moving twice.
    let inner_options = BuildCallOptions {
        initial_private_state: None,
        ..options
    };

    let callees = match (providers.contract_modules(), pinned) {
        (Some(modules), Some(at)) => Some(ChainCallees {
            modules,
            public_data: providers.public_data(),
            at,
        }),
        _ => None,
    };
    create_unproven_call_tx_from_initial_states(
        rng,
        executable,
        fetched_initial,
        inner_options,
        coin_pk,
        enc_pk,
        callees.as_ref().map(|c| c as &dyn CalleeResolver),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_runtime::ir::witnesses::NoWitnesses;
    use moonproof_runtime::ir_executable::IrExecutable;
    use crate::test_helpers::counter_ir_executable;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    async fn counter_executable_and_state() -> (
        IrExecutable<NoWitnesses>,
        moonproof_ledger::onchain_runtime::state::ContractState<InMemoryDB>,
    ) {
        let executable = counter_ir_executable().await;
        let ctor = moonproof_runtime::executable::ConstructorContext {
            initial_private_state: moonproof_runtime_ir::RuntimeValue::Null,
            initial_zswap_local_state: crate::utils::zswap_utils::CompactZswapLocalState::empty(
                CoinPublicKey([0u8; 32]),
            ),
            coin_public_key: CoinPublicKey([0u8; 32]),
            signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x11u8; 32])
                .unwrap(),
        };
        let init = executable
            .initialize(ctor, moonproof_runtime_ir::RuntimeValue::Null)
            .await
            .unwrap();
        (executable, init.initial_contract_state)
    }

    fn dummy_address() -> moonproof_ledger::coin_structure::contract::ContractAddress {
        moonproof_ledger::coin_structure::contract::ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput(
            [0x33u8; 32],
        ))
    }

    /// A call built without its block's ledger parameters is refused
    /// rather than priced against the initial ones, which the node
    /// rejects for running out of gas once fee prices have moved.
    #[tokio::test]
    async fn missing_ledger_parameters_are_refused() {
        let (executable, state) = counter_executable_and_state().await;
        let initial = InitialStates {
            contract_state: state,
            initial_private_state: RuntimeValue::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: Vec::new(),
        };
        let options = BuildCallOptions {
            contract_address: dummy_address(),
            circuit_id: CircuitId::new("increment"),
            network_id: "local-test".to_owned(),
            ..BuildCallOptions::default()
        };
        let err = create_unproven_call_tx_from_initial_states(
            &mut StdRng::seed_from_u64(7),
            &executable,
            initial,
            options,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
            None,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, ContractRuntimeError::Deserialize { .. }),
            "{err}"
        );
    }

    /// ports: unproven-call-tx.test.ts::createUnprovenCallTxFromInitialStates::should create unproven call tx from initial states without private state
    #[tokio::test]
    async fn build_unproven_call_tx_for_counter_increment() {
        let (executable, state) = counter_executable_and_state().await;
        let initial = InitialStates {
            contract_state: state,
            initial_private_state: RuntimeValue::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: crate::test_helpers::initial_ledger_parameters_bytes(),
        };
        let options = BuildCallOptions {
            contract_address: dummy_address(),
            circuit_id: CircuitId::new("increment"),
            network_id: "local-test".to_owned(),
            ..BuildCallOptions::default()
        };
        let mut rng = StdRng::seed_from_u64(0xFEED);
        let data = create_unproven_call_tx_from_initial_states(
            &mut rng,
            &executable,
            initial,
            options,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
            None,
        )
        .await
        .expect("call tx build should succeed");

        let bytes = data.tx.unproven_tx.to_tagged_bytes().unwrap();
        assert!(!bytes.is_empty());
        assert!(data.tx.new_coins.is_empty());
        let mut next_bytes = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(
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
        let initial = InitialStates {
            contract_state: state,
            initial_private_state: RuntimeValue::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: crate::test_helpers::initial_ledger_parameters_bytes(),
        };
        let options = BuildCallOptions {
            contract_address: dummy_address(),
            circuit_id: CircuitId::new("nonexistent"),
            network_id: "local-test".to_owned(),
            ..BuildCallOptions::default()
        };
        let mut rng = StdRng::seed_from_u64(1);
        let err = create_unproven_call_tx_from_initial_states(
            &mut rng,
            &executable,
            initial,
            options,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
            None,
        )
        .await
        .unwrap_err();
        assert!(format!("{err}").contains("nonexistent"));
    }

    /// ports: unproven-call-tx.test.ts::createUnprovenCallTx::should create unproven call tx without private state provider
    #[tokio::test]
    async fn serialized_call_tx_roundtrips_through_tagged_deserialize() {
        let (executable, state) = counter_executable_and_state().await;
        let initial = InitialStates {
            contract_state: state,
            initial_private_state: RuntimeValue::Null,
            zswap_chain_state_bytes: Vec::new(),
            ledger_parameters_bytes: crate::test_helpers::initial_ledger_parameters_bytes(),
        };
        let options = BuildCallOptions {
            contract_address: dummy_address(),
            circuit_id: CircuitId::new("increment"),
            network_id: "local-test".to_owned(),
            ..BuildCallOptions::default()
        };
        let mut rng = StdRng::seed_from_u64(2);
        let data = create_unproven_call_tx_from_initial_states(
            &mut rng,
            &executable,
            initial,
            options,
            CoinPublicKey([0u8; 32]),
            EncPublicKey([0u8; 32]),
            None,
        )
        .await
        .unwrap();

        let bytes = data.tx.unproven_tx.to_tagged_bytes().unwrap();
        let _tx: Transaction<
            moonproof_ledger::signatures::Signature,
            moonproof_ledger::ledger::structure::ProofPreimageMarker,
            moonproof_ledger::transient_crypto::commitment::PedersenRandomness,
            InMemoryDB,
        > = moonproof_ledger::serialize::tagged_deserialize(&mut bytes.as_slice())
            .expect("unproven call tx bytes must tagged_deserialize");
    }
}
