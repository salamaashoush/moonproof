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
use moonproof_ledger::coin_structure::coin::Info as CoinInfo;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::construct::ContractCallPrototype;
use moonproof_ledger::ledger::structure::LedgerParameters;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::zswap::ledger::State as ZswapChainState;
use rand::{CryptoRng, Rng};

use crate::chain_state::{query_public_at, query_with_private_state_at};
use crate::cross_contract::{CalleeResolver, ChainCallees};
use crate::error::{ContractRuntimeError, ContractsError, Result};
use crate::fee_balancing::{apply_fee_balancing, FeeBalancingConfig};
use crate::providers::{
    HasContractModules, HasPrivateState, HasPublicData, HasWallet, PrivateStateProvider,
    PublicDataProvider, WalletProvider,
};
use crate::transaction::{CachedStateIdentity, CachedStates, TransactionContextImpl};
use crate::tx_model::{UnsubmittedCallTxData, UnsubmittedTxData};
use crate::types::{
    BlockHash, CallEvent, CallResult, CallResultPrivate, CallResultPublic, CircuitId,
    CoinPublicKey, ContractStateQueryAt, EncPublicKey, PrivateStateId,
};
use crate::utils::ledger_utils::{
    build_contract_call_prototypes, create_unproven_ledger_call_tx, ttl_one_hour, AssembledCall,
    ContractCallParts,
};
use crate::utils::zswap_utils::{create_encryption_public_key_resolver, zswap_state_to_new_coins};
use moonproof_runtime::executable::{CircuitCallContext, ExecuteCircuitResult};
use moonproof_runtime::ir::interp::EmittedEvent;
use moonproof_runtime::ir::witnesses::Witnesses;
use moonproof_runtime::ir_executable::IrExecutable;
use moonproof_runtime::zswap_local::CompactZswapLocalState;
use moonproof_runtime::CalleeCall;
use moonproof_runtime_ir::RuntimeValue;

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
    /// into the shielded-output resolver so circuits that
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
    pub serialize_next_private_state: Option<crate::submit_call_tx::PrivateStateSerializer>,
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
    /// shielded-offer builder. For the counter-style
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
    ensure_circuit_declared(executable, &options.circuit_id)?;
    let ledger_parameters = decode_ledger_parameters(&initial.ledger_parameters_bytes)?;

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
    let (exec, callee_calls, callee_chain_states) = Box::pin(run_call_tree(
        rng,
        executable,
        options.circuit_id.as_str(),
        ctx,
        options.args,
        callees,
    ))
    .await?;

    // (2) Build one ContractCallPrototype per call, callees first in
    // the order they returned and the root last, as midnight-js 5
    // orders them. A callee reuses the randomness its caller committed
    // to it with; the root, no one's callee, samples its own.
    let input_for_result = exec.input.clone();
    let output_for_result = exec.output.clone();
    let priv_outputs_for_result = exec.private_transcript_outputs.clone();
    let public_transcript_for_result = exec.public_transcript.clone();
    let mut calls = callee_call_parts(&callee_calls);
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
    let prototypes =
        build_contract_call_prototypes(calls, &ledger_parameters, options.current_time)?;
    let root_partitioned_transcript = prototypes.last().map_or((None, None), |root| {
        (
            root.guaranteed_public_transcript.clone(),
            root.fallible_public_transcript.clone(),
        )
    });

    let tx = assemble_unproven_tx(
        rng,
        prototypes,
        CallTreeParts {
            callee_calls: &callee_calls,
            callee_chain_states: &callee_chain_states,
            root_zswap_local_state: &exec.next_zswap_local_state,
            root_chain_state_bytes: &initial.zswap_chain_state_bytes,
        },
        TxSettings {
            coin_public_key,
            encryption_public_key,
            additional_keys: options.additional_coin_enc_public_key_mappings.clone(),
            network_id: &options.network_id,
            current_time: options.current_time,
            fee_balancing: options.fee_balancing.as_ref(),
        },
    )?;
    let unproven_tx = crate::tx_phase::UnprovenTx::new(tx);

    // (5) `new_coins`: the subset of the circuit's emitted outputs
    // that are addressed to the calling wallet's coin public key.
    // The wallet uses this list to start watching for the produced
    // coins on the next sync — the indexer's
    // `shieldedTransactions` stream surfaces them once the tx lands.
    let new_coins = new_coins_for(
        &coin_public_key,
        &exec.next_zswap_local_state,
        &callee_calls,
    );

    Ok(UnsubmittedCallTxData {
        result: CallResult {
            public: CallResultPublic {
                next_contract_state: exec.next_contract_state,
                public_transcript: public_transcript_for_result,
                partitioned_transcript: root_partitioned_transcript,
                events: call_events(exec.emitted_events),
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

/// What [`assemble_unproven_tx`] reads of a run call tree.
#[derive(Clone, Copy)]
struct CallTreeParts<'a> {
    callee_calls: &'a [CalleeCall],
    callee_chain_states: &'a HashMap<ContractAddress, Vec<u8>>,
    root_zswap_local_state: &'a CompactZswapLocalState,
    root_chain_state_bytes: &'a [u8],
}

/// How [`assemble_unproven_tx`] keys, dates and balances the transaction.
struct TxSettings<'a> {
    coin_public_key: CoinPublicKey,
    encryption_public_key: EncPublicKey,
    additional_keys: Option<HashMap<CoinPublicKey, EncPublicKey>>,
    network_id: &'a str,
    current_time: Timestamp,
    fee_balancing: Option<&'a FeeBalancingConfig>,
}

/// The unproven transaction for every call in the tree.
///
/// Each call's coins are anchored, when it spends a coin settled on
/// chain, in its own contract's view of the commitment tree: the root's
/// from the input state, a callee's from the state read beside its
/// contract state. The transaction is intentionally **unbalanced** when
/// the contract emitted an `Output(Contract(self))` without a matching
/// input (e.g. Compact's `receiveShielded(coin)`): the wallet-side
/// balancer picks coins, builds a balancing offer, and merges it in
/// (midnight-wallet's `Transacting.ts::balanceTransaction`). Dust fees
/// are balanced here, before serialization and proving, when
/// [`BuildCallOptions::fee_balancing`] asks for it.
fn assemble_unproven_tx<R: Rng + CryptoRng>(
    rng: &mut R,
    prototypes: Vec<ContractCallPrototype<InMemoryDB>>,
    tree: CallTreeParts<'_>,
    settings: TxSettings<'_>,
) -> Result<moonproof_wallet::UnprovenTransaction> {
    let resolver = create_encryption_public_key_resolver(
        settings.coin_public_key,
        settings.encryption_public_key,
        settings.additional_keys,
    );
    let root_chain_state = chain_state_for_inputs(
        tree.root_zswap_local_state,
        tree.root_chain_state_bytes,
        "unproven_call_tx::tagged_deserialize(ZswapChainState)",
    )?;
    let callee_chain_state =
        callee_chain_states_for_inputs(tree.callee_calls, tree.callee_chain_states)?;
    let assembled = assemble_calls(
        prototypes,
        tree.callee_calls,
        &callee_chain_state,
        tree.root_zswap_local_state,
        root_chain_state.as_ref(),
    )?;
    let tx = create_unproven_ledger_call_tx(
        rng,
        assembled,
        &resolver,
        settings.network_id,
        ttl_one_hour(settings.current_time),
    )?;
    balance_if_configured(rng, tx, settings.fee_balancing, settings.network_id)
}

fn ensure_circuit_declared<W: Witnesses + 'static>(
    executable: &IrExecutable<W>,
    circuit_id: &CircuitId,
) -> Result<()> {
    let declared = executable.provable_circuit_ids();
    if declared.iter().any(|c| c == circuit_id) {
        return Ok(());
    }
    Err(ContractRuntimeError::Provider {
        provider: "unproven_call_tx",
        message: format!(
            "Circuit '{}' is undefined — declared circuits: {}",
            circuit_id.as_str(),
            declared
                .iter()
                .map(moonproof_runtime::CircuitId::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    })
}

fn decode_ledger_parameters(bytes: &[u8]) -> Result<LedgerParameters> {
    tagged_deserialize(&mut &bytes[..]).map_err(|source| ContractRuntimeError::Deserialize {
        context: "ledger parameters of the block the call is built against",
        source,
    })
}

type CallTreeRun = (
    ExecuteCircuitResult,
    Vec<CalleeCall>,
    HashMap<ContractAddress, Vec<u8>>,
);

async fn run_call_tree<W, R>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    circuit: &str,
    ctx: CircuitCallContext,
    args: RuntimeValue,
    callees: Option<&dyn CalleeResolver>,
) -> Result<CallTreeRun>
where
    W: Witnesses + 'static,
    R: Rng + CryptoRng,
{
    match callees {
        None => Ok((
            executable.execute_circuit(circuit, ctx, args).await?,
            Vec::new(),
            HashMap::new(),
        )),
        Some(resolver) => {
            let (tree, chain_states) = Box::pin(crate::cross_contract::execute_call_tree(
                rng, executable, circuit, ctx, args, resolver,
            ))
            .await?;
            Ok((tree.root, tree.callees, chain_states))
        }
    }
}

fn callee_call_parts(callee_calls: &[CalleeCall]) -> Vec<ContractCallParts> {
    callee_calls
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
        .collect()
}

fn callee_chain_states_for_inputs(
    callee_calls: &[CalleeCall],
    chain_state_bytes: &HashMap<ContractAddress, Vec<u8>>,
) -> Result<HashMap<ContractAddress, ZswapChainState<InMemoryDB>>> {
    let mut states = HashMap::new();
    for call in callee_calls {
        if states.contains_key(&call.contract_address) {
            continue;
        }
        let bytes = chain_state_bytes
            .get(&call.contract_address)
            .map_or(&[][..], Vec::as_slice);
        let state = chain_state_for_inputs(
            &call.zswap_local_state,
            bytes,
            "unproven_call_tx::tagged_deserialize(callee ZswapChainState)",
        )?;
        if let Some(state) = state {
            states.insert(call.contract_address, state);
        }
    }
    Ok(states)
}

fn assemble_calls<'a>(
    mut prototypes: Vec<ContractCallPrototype<InMemoryDB>>,
    callee_calls: &'a [CalleeCall],
    callee_chain_state: &'a HashMap<ContractAddress, ZswapChainState<InMemoryDB>>,
    root_zswap_local_state: &'a CompactZswapLocalState,
    root_chain_state: Option<&'a ZswapChainState<InMemoryDB>>,
) -> Result<Vec<AssembledCall<'a>>> {
    let root_prototype = prototypes
        .pop()
        .ok_or_else(|| ContractRuntimeError::Provider {
            provider: "unproven_call_tx",
            message: "the call tree produced no prototype for the root call".to_owned(),
        })?;
    let mut assembled: Vec<AssembledCall<'a>> = callee_calls
        .iter()
        .zip(prototypes)
        .map(|(call, prototype)| AssembledCall {
            prototype,
            zswap_local_state: &call.zswap_local_state,
            zswap_chain_state: callee_chain_state.get(&call.contract_address),
        })
        .collect();
    assembled.push(AssembledCall {
        prototype: root_prototype,
        zswap_local_state: root_zswap_local_state,
        zswap_chain_state: root_chain_state,
    });
    Ok(assembled)
}

fn balance_if_configured<R: Rng + CryptoRng>(
    rng: &mut R,
    tx: moonproof_wallet::UnprovenTransaction,
    fee_balancing: Option<&FeeBalancingConfig>,
    network_id: &str,
) -> Result<moonproof_wallet::UnprovenTransaction> {
    match fee_balancing {
        Some(config) => apply_fee_balancing(rng, tx, config, network_id),
        None => Ok(tx),
    }
}

fn call_events(events: Vec<EmittedEvent>) -> Vec<CallEvent> {
    events
        .into_iter()
        .map(|event| CallEvent {
            contract_address: event.contract_address,
            event,
        })
        .collect()
}

fn new_coins_for(
    coin_public_key: &CoinPublicKey,
    root_zswap_local_state: &CompactZswapLocalState,
    callee_calls: &[CalleeCall],
) -> Vec<CoinInfo> {
    let mut new_coins = zswap_state_to_new_coins(coin_public_key, root_zswap_local_state);
    for call in latest_call_per_callee(callee_calls) {
        new_coins.extend(zswap_state_to_new_coins(
            coin_public_key,
            &call.zswap_local_state,
        ));
    }
    new_coins
}

/// The zswap chain state a call's inputs prove against, deserialized
/// only when the call spends a coin: pure outputs never consult it.
fn chain_state_for_inputs(
    zswap_local_state: &CompactZswapLocalState,
    bytes: &[u8],
    context: &'static str,
) -> Result<Option<ZswapChainState<InMemoryDB>>> {
    if zswap_local_state.inputs.is_empty() || bytes.is_empty() {
        return Ok(None);
    }
    tagged_deserialize(&mut &bytes[..])
        .map(Some)
        .map_err(|source| ContractRuntimeError::Deserialize { context, source })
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
    create_unproven_call_tx_in_scope(rng, executable, providers, options, None).await
}

/// [`create_unproven_call_tx`] within a scoped transaction. Port of TS
/// `createUnprovenCallTx(providers, options, transactionContext)`.
///
/// The first call in the scope reads the contract's states at the
/// latest block and caches them, with the block, in `scope`; every
/// later call runs against the cached states, which each merged call
/// advances, and reads its callees at the same block. A call for a
/// different contract or private-state id than the cached one is
/// refused ([`ContractsError::ScopedTransactionIdentityMismatch`]).
///
/// # Errors
///
/// As [`create_unproven_call_tx`], plus the identity mismatch.
pub async fn create_unproven_call_tx_in_scope<W, R, C>(
    rng: &mut R,
    executable: &IrExecutable<W>,
    providers: &C,
    options: BuildCallOptions,
    scope: Option<&TransactionContextImpl>,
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

    let identity = CachedStateIdentity {
        contract_address: options.contract_address,
        private_state_id: options.private_state_id.clone(),
    };
    let cached = scope
        .map(|scope| {
            scope
                .get_current_states_for_identity(&identity)
                .map(|states| states.map(|states| (states, scope.cached_block_hash())))
        })
        .transpose()?
        .flatten();

    let (fetched_initial, pinned) = if let Some((states, block)) = cached {
        // The private-state path runs against the state the scope's
        // last call left; the public path, like TS, against none but
        // what the caller supplies.
        let private_state = if options.private_state_id.is_some() {
            states
                .private_state
                .or_else(|| options.initial_private_state.clone())
        } else {
            options.initial_private_state.clone()
        };
        let initial = InitialStates {
            contract_state: states.contract_state,
            initial_private_state: private_state
                .ok_or_else(|| missing_initial_private_state(&options))?,
            zswap_chain_state_bytes: states.zswap_chain_state_bytes,
            ledger_parameters_bytes: states.ledger_parameters_bytes,
        };
        (initial, block.map(ContractStateQueryAt::BlockHash))
    } else {
        // With callees to resolve, every state in the tree is read
        // at one block: the latest when the call is built
        // (midnight-js 5 pins the same way). A scope keeps the block
        // so its later calls read their callees there too.
        let block_hash = if providers.contract_modules().is_some() {
            Some(latest_block_hash(providers.public_data()).await?)
        } else {
            None
        };
        let pinned = block_hash.clone().map(ContractStateQueryAt::BlockHash);
        let initial_private_state = options
            .initial_private_state
            .clone()
            .ok_or_else(|| missing_initial_private_state(&options))?;
        let initial = read_initial_states(
            providers,
            &options.contract_address,
            options.private_state_id.as_ref(),
            initial_private_state,
            pinned.clone(),
        )
        .await?;
        if let Some(scope) = scope {
            scope.cache_states_at(
                CachedStates {
                    contract_state: initial.contract_state.clone(),
                    zswap_chain_state_bytes: initial.zswap_chain_state_bytes.clone(),
                    ledger_parameters_bytes: initial.ledger_parameters_bytes.clone(),
                    private_state: options
                        .private_state_id
                        .is_some()
                        .then(|| initial.initial_private_state.clone()),
                },
                identity,
                block_hash,
            );
        }
        (initial, pinned)
    };

    // Move options into the inner call — the initial private state now
    // lives in `fetched_initial`.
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

async fn latest_block_hash<D: PublicDataProvider + ?Sized>(public_data: &D) -> Result<BlockHash> {
    let block = public_data.query_block(None).await?.ok_or_else(|| {
        ContractRuntimeError::NotFound(
            "the indexer reports no block to read the call tree at".to_owned(),
        )
    })?;
    Ok(BlockHash::new(block.hash))
}

fn missing_initial_private_state(options: &BuildCallOptions) -> ContractRuntimeError {
    if options.private_state_id.is_some() {
        // The provider stores opaque bytes; deserializing them back into
        // a [`RuntimeValue`] is the caller's concern.
        ContractRuntimeError::Provider {
            provider: "unproven_call_tx",
            message: "private_state_id was set but initial_private_state was None — \
                      callers must supply the typed initial private state alongside \
                      the id; opaque-bytes → typed-state deserialization is a \
                      caller-side concern"
                .to_owned(),
        }
    } else {
        // Stateless contracts pass `RuntimeValue::Null`; stateful ones
        // without a `private_state_id` must still supply the state.
        ContractRuntimeError::Contracts(ContractsError::IncompleteCallTxPrivateStateConfig)
    }
}

/// Read the contract's states from the chain, at `pinned` when given.
async fn read_initial_states<C>(
    providers: &C,
    contract_address: &moonproof_ledger::coin_structure::contract::ContractAddress,
    private_state_id: Option<&PrivateStateId>,
    initial_private_state: RuntimeValue,
    pinned: Option<ContractStateQueryAt>,
) -> Result<InitialStates>
where
    C: HasPrivateState + HasPublicData + ?Sized,
{
    if let Some(psi) = private_state_id {
        let states = query_with_private_state_at(
            providers.public_data(),
            providers.private_state(),
            contract_address,
            psi,
            pinned,
        )
        .await?;
        Ok(InitialStates {
            contract_state: states.contract_state,
            initial_private_state,
            zswap_chain_state_bytes: states.zswap_chain_state_bytes,
            ledger_parameters_bytes: states.ledger_parameters_bytes,
        })
    } else {
        let states = query_public_at(providers.public_data(), contract_address, pinned).await?;
        Ok(InitialStates {
            contract_state: states.contract_state,
            initial_private_state,
            zswap_chain_state_bytes: states.zswap_chain_state_bytes,
            ledger_parameters_bytes: states.ledger_parameters_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::counter_ir_executable;
    use moonproof_ledger::ledger::structure::Transaction;
    use moonproof_runtime::ir::witnesses::NoWitnesses;
    use moonproof_runtime::ir_executable::IrExecutable;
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
            signing_key: moonproof_ledger::signatures::schnorr_signing_key(&[0x11u8; 32]).unwrap(),
            time: None,
        };
        let init = executable
            .initialize(ctor, moonproof_runtime_ir::RuntimeValue::Null)
            .await
            .unwrap();
        (executable, init.initial_contract_state)
    }

    fn dummy_address() -> moonproof_ledger::coin_structure::contract::ContractAddress {
        moonproof_ledger::coin_structure::contract::ContractAddress(
            moonproof_ledger::base_crypto::hash::HashOutput([0x33u8; 32]),
        )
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

    /// ports: `unproven-call-tx.test.ts::createUnprovenCallTxFromInitialStates::should create unproven call tx from initial states without private state`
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
        assert_ne!(bytes, [] as [u8; 0]);
        assert_eq!(
            data.tx.new_coins,
            [] as [moonproof_ledger::coin_structure::coin::Info; 0]
        );
        let mut next_bytes = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(
            &data.result.public.next_contract_state,
            &mut next_bytes,
        )
        .unwrap();
        assert!(next_bytes.len() > 16);
    }

    /// ports: `unproven-call-tx.test.ts::createUnprovenCallTxFromInitialStates::should fail when circuit fails at runtime`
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

    /// ports: `unproven-call-tx.test.ts::createUnprovenCallTx::should create unproven call tx without private state provider`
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
