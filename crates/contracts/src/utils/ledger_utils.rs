//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/utils/ledger-utils.ts`.
//!
//! Translators that turn an executed circuit's output
//! ([`moonproof_runtime::executable::InitializeResult`] /
//! [`moonproof_runtime::executable::ExecuteCircuitResult`]) into a
//! `ContractDeploy` / `ContractCallPrototype` and embed those in an
//! unproven transaction ready for the submit pipeline.
//!
//! # Scope landed in this port slice
//!
//! The contract-**deploy** path is complete: [`build_contract_deploy`]
//! returns a `ContractDeploy` along with its deterministically-derived
//! address plus the initial contract state, and
//! [`wrap_deploy_in_transaction`] wraps it in a zero-zswap-offer
//! `Transaction::from_intents` matching TS
//! `createUnprovenLedgerDeployTx` for the no-zswap-leg case.
//!
//! The contract-**call** path is sketched: [`build_contract_call_prototype`]
//! assembles a `ContractCallPrototype` from the executed circuit's
//! transcripts + I/O + commitment randomness. Embedding the prototype
//! inside an Intent (via `Intent::add_call`) plus wrapping a zswap
//! offer around the transaction is wired through in the
//! corresponding `unproven_call_tx` port slice.

use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::coin::{PublicAddress, TokenType};
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::construct::{
    partition_transcripts, ContractCallPrototype, PreTranscript,
};
use moonproof_ledger::ledger::structure::{
    ContractDeploy, Intent, LedgerParameters, MaintenanceUpdate, ProofPreimageMarker,
};
use moonproof_ledger::ledger::structure::{Transaction, UnshieldedOffer, UtxoOutput, UtxoSpend};
use moonproof_ledger::onchain_runtime::communication_commitment;
use moonproof_ledger::onchain_runtime::context::ClaimedUnshieldedSpendsKey;
use moonproof_ledger::onchain_runtime::context::QueryContext;
use moonproof_ledger::onchain_runtime::ops::Op;
use moonproof_ledger::onchain_runtime::result_mode::{ResultModeGather, ResultModeVerify};
use moonproof_ledger::onchain_runtime::state::{ContractOperation, ContractState};
use moonproof_ledger::onchain_runtime::transcript::Transcript;
use moonproof_ledger::signatures::Signature;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PedersenRandomness;
use moonproof_ledger::transient_crypto::curve::Fr;
use moonproof_ledger::zswap::ledger::State as ZswapChainState;
use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, Result};
use crate::types::CircuitId;
use crate::utils::zswap_utils::{
    assert_receives_match_claims, zswap_calls_to_segmented_offer, CompactZswapLocalState,
    EncryptionPublicKeyResolver, ZswapCallContribution,
};

/// Default TTL stamped on deploy / call intents when the caller
/// doesn't specify one. Matches TS `ttlOneHour()`.
#[must_use]
pub fn ttl_one_hour(current_time: Timestamp) -> Timestamp {
    current_time + moonproof_ledger::base_crypto::time::Duration::from_secs(60 * 60)
}

/// Build the single-intent map the runtime hands to
/// `Transaction::from_intents` / `Transaction::new`. Mirrors
/// `moonproof_ledger::ledger::test_utilities::test_intents` but lives in the
/// non-test feature surface — `test-utilities` is a dev-only feature
/// of `midnight-ledger`, so we replicate the helper here so library
/// callers can build runtime txs without enabling the feature.
///
/// Always inserts the supplied intent at segment id `1` and stamps a
/// 1-hour TTL via [`ttl_one_hour`]. Identical-shape output to
/// `test_intents` — drop-in replacement.
pub fn one_intent_at_segment_one<R: Rng + CryptoRng + ?Sized>(
    rng: &mut R,
    calls: Vec<ContractCallPrototype<InMemoryDB>>,
    updates: Vec<MaintenanceUpdate<InMemoryDB>>,
    deploys: Vec<ContractDeploy<InMemoryDB>>,
    tblock: Timestamp,
) -> moonproof_ledger::storage::storage::HashMap<
    u16,
    Intent<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>,
    InMemoryDB,
> {
    let intents = moonproof_ledger::storage::storage::HashMap::<
        u16,
        Intent<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>,
        InMemoryDB,
    >::new();
    intents.insert(
        1,
        Intent::new(
            rng,
            None,
            None,
            calls,
            updates,
            deploys,
            None,
            ttl_one_hour(tblock),
        ),
    )
}

/// Build a [`ContractDeploy`] from an initial [`ContractState`]. The
/// deploy's address is deterministically derived from the contract
/// state + a fresh nonce sampled from `rng`.
///
/// Returns the deploy, the derived address, and a clone of the initial
/// state (the returned state mirrors TS
/// `createUnprovenLedgerDeployTx`'s return triple).
///
/// # Errors
///
/// Pure local logic — never errors in practice. Returns `Result` for
/// future-proofing against midnight-ledger API changes that might
/// fallibly-construct the deploy.
pub fn build_contract_deploy<R: Rng + CryptoRng>(
    rng: &mut R,
    initial_state: ContractState<InMemoryDB>,
) -> Result<(
    ContractDeploy<InMemoryDB>,
    ContractAddress,
    ContractState<InMemoryDB>,
)> {
    if let Some(limit) = moonproof_ledger::MAX_CONTRACT_OPERATIONS {
        let operations = initial_state.operations.size() as u64;
        if operations > limit {
            return Err(ContractRuntimeError::Provider {
                provider: "ledger_utils::build_contract_deploy",
                message: format!(
                    "contract declares {operations} operations; the ledger accepts at most \
                     {limit} per contract, so split it into several contracts"
                ),
            });
        }
    }
    let deploy = ContractDeploy::new(rng, initial_state.clone());
    let address = deploy.address();
    Ok((deploy, address, initial_state))
}

/// Look up a circuit's [`ContractOperation`] in the contract's
/// operations map, returning a diagnostic error when absent.
///
/// Port of TS `assertDefined(op, "Operation '...' is undefined ...")`.
pub fn required_operation(
    state: &ContractState<InMemoryDB>,
    circuit_id: &CircuitId,
) -> Result<ContractOperation> {
    let key: moonproof_ledger::onchain_runtime::state::EntryPointBuf =
        circuit_id.as_str().as_bytes().into();
    state
        .operations
        .get(&key)
        .map(|op| (*op).clone())
        .ok_or_else(|| ContractRuntimeError::Provider {
            provider: "ledger_utils::required_operation",
            message: format!(
                "operation '{}' is undefined for contract state",
                circuit_id.as_str()
            ),
        })
}

/// Inputs to [`build_contract_call_prototype`]. Bundled to keep the
/// call site readable and to let future port slices add fields without
/// a call-site churn cycle.
pub struct ContractCallPrototypeInputs {
    pub contract_address: ContractAddress,
    pub circuit_id: CircuitId,
    pub initial_contract_state: ContractState<InMemoryDB>,
    pub input: AlignedValue,
    pub output: AlignedValue,
    /// The full public-transcript ops the circuit emitted in
    /// `ResultModeGather` mode — we convert to `ResultModeVerify` and
    /// partition into guaranteed + fallible halves via
    /// [`partition_transcripts`] before handing to the ledger.
    pub public_transcript_ops: Vec<Op<ResultModeGather, InMemoryDB>>,
    pub private_transcript_outputs: Vec<AlignedValue>,
    pub communication_commitment_rand: Fr,
    /// Read-results gathered while executing `Op::Popeq` ops. Each
    /// `Op::Popeq` in `public_transcript_ops` consumes one entry from
    /// this `Vec` during the gather→verify translation. Must be the
    /// same length as the count of `Op::Popeq` ops. Empty for
    /// circuits that don't read storage.
    pub popeq_read_results: Vec<AlignedValue>,
    /// The parameters of the block the call is built against. The
    /// partition prices the transcript against their cost model; the
    /// ledger's initial parameters are not a substitute, since fee
    /// prices move per block and a stale model puts the
    /// guaranteed/fallible boundary where the node refuses the
    /// guaranteed segment for running out of gas.
    pub ledger_parameters: LedgerParameters,
}

/// Build a [`moonproof_ledger::ledger::construct::ContractCallPrototype`] from
/// inputs. Mirrors TS `new ContractCallPrototype(...)`. The prototype
/// is then attached to an `Intent` via `Intent::add_call` in the
/// caller.
///
/// # Errors
///
/// Returns [`ContractRuntimeError::Provider`] when the requested
/// circuit id isn't declared on the initial contract state — matches
/// TS `assertDefined(op, ...)` behaviour.
pub fn build_contract_call_prototype(
    inputs: ContractCallPrototypeInputs,
) -> Result<moonproof_ledger::ledger::construct::ContractCallPrototype<InMemoryDB>> {
    let ledger_parameters = inputs.ledger_parameters;
    let call = ContractCallParts {
        contract_address: inputs.contract_address,
        circuit_id: inputs.circuit_id,
        initial_contract_state: inputs.initial_contract_state,
        caller: None,
        input: inputs.input,
        output: inputs.output,
        public_transcript_ops: inputs.public_transcript_ops,
        private_transcript_outputs: inputs.private_transcript_outputs,
        communication_commitment_rand: inputs.communication_commitment_rand,
        popeq_read_results: inputs.popeq_read_results,
    };
    build_contract_call_prototypes(vec![call], &ledger_parameters, Timestamp::from_secs(0))?
        .pop()
        .ok_or_else(|| ContractRuntimeError::Provider {
            provider: "ledger_utils::partition_transcripts",
            message: "partition_transcripts returned an empty result vector".to_owned(),
        })
}

/// One call of a transaction's call tree, as executed.
pub struct ContractCallParts {
    pub contract_address: ContractAddress,
    pub circuit_id: CircuitId,
    /// The contract's state when the call began.
    pub initial_contract_state: ContractState<InMemoryDB>,
    /// The contract whose circuit made this call; `None` for the call
    /// the transaction makes itself.
    pub caller: Option<ContractAddress>,
    pub input: AlignedValue,
    pub output: AlignedValue,
    /// The public transcript in `ResultModeGather` mode, translated to
    /// `ResultModeVerify` against [`Self::popeq_read_results`].
    pub public_transcript_ops: Vec<Op<ResultModeGather, InMemoryDB>>,
    pub private_transcript_outputs: Vec<AlignedValue>,
    /// For a cross-contract callee, the randomness its caller committed
    /// to the call with; fresh for the call the transaction makes.
    pub communication_commitment_rand: Fr,
    pub popeq_read_results: Vec<AlignedValue>,
}

/// Build the prototypes for every call of a call tree, partitioning
/// their transcripts together: the partition matches each callee to the
/// caller that claimed it by communication commitment, and a callee
/// claimed in its caller's guaranteed section must itself be
/// guaranteed. Prototypes come back in the order of `calls`.
///
/// # Errors
///
/// When a call names an operation its contract does not declare, an
/// operation without a verifier key on ledger 9, a transcript whose
/// read results do not pair with its `Popeq` ops, or a set of calls the
/// partition refuses (a claim graph that is not a forest).
pub fn build_contract_call_prototypes(
    calls: Vec<ContractCallParts>,
    ledger_parameters: &LedgerParameters,
    tblock: Timestamp,
) -> Result<Vec<moonproof_ledger::ledger::construct::ContractCallPrototype<InMemoryDB>>> {
    struct Prepared {
        call: ContractCallParts,
        op: ContractOperation,
        key_location: moonproof_ledger::transient_crypto::proofs::KeyLocation,
    }
    let mut prepared = Vec::with_capacity(calls.len());
    let mut pre_transcripts = Vec::with_capacity(calls.len());
    for mut call in calls {
        let op = required_operation(&call.initial_contract_state, &call.circuit_id)?;
        // Ledger 9 names a call's keys by contract and deployed verifier
        // key, as midnight-js 5 does; ledger 8 tooling expects the bare
        // circuit id.
        let location = if moonproof_ledger::ERA == moonproof_ledger::LedgerEra::V9 {
            crate::key_location::ContractKeyLocation::for_operation(
                call.contract_address,
                &call.circuit_id,
                &op,
            )?
            .encode()
        } else {
            call.circuit_id.as_str().to_owned()
        };
        let key_location = moonproof_ledger::transient_crypto::proofs::KeyLocation(
            std::borrow::Cow::Owned(location),
        );
        let program = verify_mode_program(
            std::mem::take(&mut call.public_transcript_ops),
            std::mem::take(&mut call.popeq_read_results),
        )?;
        let mut context = QueryContext::new(
            call.initial_contract_state.data.clone(),
            call.contract_address,
        );
        context.call_context.tblock = tblock;
        context.call_context.balance = call.initial_contract_state.balance.clone();
        context.call_context.caller = call
            .caller
            .map(moonproof_ledger::coin_structure::coin::PublicAddress::Contract);
        pre_transcripts.push(PreTranscript::<InMemoryDB> {
            context,
            program,
            comm_comm: Some(communication_commitment(
                call.input.clone(),
                call.output.clone(),
                call.communication_commitment_rand,
            )),
        });
        prepared.push(Prepared {
            call,
            op,
            key_location,
        });
    }

    let partitioned = partition_transcripts::<InMemoryDB>(&pre_transcripts, ledger_parameters)
        .map_err(|e| ContractRuntimeError::Provider {
            provider: "ledger_utils::partition_transcripts",
            message: format!("partition_transcripts failed: {e:?}"),
        })?;
    if partitioned.len() != prepared.len() {
        return Err(ContractRuntimeError::Provider {
            provider: "ledger_utils::partition_transcripts",
            message: format!(
                "partition_transcripts returned {} transcript pairs for {} calls",
                partitioned.len(),
                prepared.len()
            ),
        });
    }
    Ok(prepared
        .into_iter()
        .zip(partitioned)
        .map(
            |(p, (guaranteed_public_transcript, fallible_public_transcript))| {
                moonproof_ledger::ledger::construct::ContractCallPrototype {
                    address: p.call.contract_address,
                    entry_point: p.call.circuit_id.as_str().as_bytes().into(),
                    op: p.op,
                    guaranteed_public_transcript,
                    fallible_public_transcript,
                    private_transcript_outputs: p.call.private_transcript_outputs,
                    input: p.call.input,
                    output: p.call.output,
                    communication_commitment_rand: p.call.communication_commitment_rand,
                    key_location: p.key_location,
                }
            },
        )
        .collect())
}

/// Translate a gather-mode transcript into the verify-mode program the
/// partition reruns: every `Op::Popeq` takes the next read result, in
/// the order they fired.
fn verify_mode_program(
    ops: Vec<Op<ResultModeGather, InMemoryDB>>,
    popeq_read_results: Vec<AlignedValue>,
) -> Result<Vec<Op<ResultModeVerify, InMemoryDB>>> {
    // The translate closure maps `ResultModeGather::ReadResult = ()`
    // (returned for every op) to `ResultModeVerify::ReadResult =
    // AlignedValue` (consumed only by `Op::Popeq`), matching the
    // `program_with_results(prog, &[read1, read2, ...])` pattern in
    // `midnight-ledger/ledger/tests/fallible.rs`.
    let mut popeq_iter = popeq_read_results.into_iter();
    let mut popeq_drained = false;
    let verify_mode_ops: Vec<Op<ResultModeVerify, InMemoryDB>> = ops
        .into_iter()
        .map(|op| {
            op.translate::<ResultModeVerify, _>(|()| {
                if let Some(v) = popeq_iter.next() {
                    v
                } else {
                    popeq_drained = true;
                    AlignedValue::from(())
                }
            })
        })
        .filter(|op| match op {
            // `partition_transcripts` / `split_at` choke on zero-path
            // Idx ops and zero-n Ins/Concat ops — mirror the filter
            // `program_with_results` uses in ledger/tests/fallible.rs.
            Op::Idx { path, .. } => !path.is_empty(),
            Op::Ins { n, .. } => *n != 0,
            _ => true,
        })
        .collect();
    if popeq_drained {
        return Err(ContractRuntimeError::Provider {
            provider: "ledger_utils::build_contract_call_prototype",
            message: "circuit emitted more Op::Popeq ops than the executable's \
                      popeq_read_results supplied — every Popeq must be paired \
                      with a gather-mode read result"
                .to_owned(),
        });
    }
    let leftover = popeq_iter.count();
    if leftover > 0 {
        return Err(ContractRuntimeError::Provider {
            provider: "ledger_utils::build_contract_call_prototype",
            message: format!(
                "executable supplied {leftover} more popeq_read_results than the \
                 circuit consumed; pair each Op::Popeq with exactly one read result"
            ),
        });
    }
    Ok(verify_mode_ops)
}

/// The unshielded outputs a transcript pays to users: each claimed
/// unshielded spend addressed to a user, in a token other than Dust.
/// Port of midnight-js 5's `extractUserAddressedOutputs`.
///
/// # Errors
///
/// When a user-addressed spend names a shielded token: an unshielded
/// offer cannot carry it, and the ledger matches such a claim against
/// unshielded outputs only, so the transaction could never verify.
pub fn user_addressed_unshielded_outputs(
    transcript: Option<&Transcript<InMemoryDB>>,
) -> Result<Vec<UtxoOutput>> {
    let Some(transcript) = transcript else {
        return Ok(Vec::new());
    };
    let mut outputs = Vec::new();
    for entry in transcript.effects.claimed_unshielded_spends.iter() {
        let (key, value) = &*entry;
        let ClaimedUnshieldedSpendsKey(token_type, address) = &**key;
        let PublicAddress::User(owner) = address else {
            continue;
        };
        let type_ = match token_type {
            TokenType::Unshielded(token) => *token,
            TokenType::Dust => continue,
            TokenType::Shielded(token) => {
                return Err(ContractRuntimeError::Provider {
                    provider: "ledger_utils::user_addressed_unshielded_outputs",
                    message: format!(
                        "a transcript claims an unshielded spend of shielded token {} to a \
                         user; no unshielded output can carry a shielded token",
                        hex::encode(token.0 .0)
                    ),
                });
            }
        };
        outputs.push(UtxoOutput {
            value: **value,
            owner: *owner,
            type_,
        });
    }
    Ok(outputs)
}

/// One call of a call tree, ready to assemble: its prototype, its
/// transcripts already partitioned, and its shielded activity.
pub struct AssembledCall<'a> {
    pub prototype: ContractCallPrototype<InMemoryDB>,
    pub zswap_local_state: &'a CompactZswapLocalState,
    /// The calling contract's own view of the commitment tree; needed
    /// only when the call spends a coin settled on chain.
    pub zswap_chain_state: Option<&'a ZswapChainState<InMemoryDB>>,
}

/// The first segment id a contract-call intent may take at random, as
/// the ledger's `SegmentSpecifier::Random` and midnight-js 5's
/// `Transaction.fromPartsRandomized` draw it: segment 0 is the
/// guaranteed segment, and 1 is the fixed segment other builders use.
const FIRST_RANDOM_SEGMENT: u16 = 2;

/// Assemble the unproven transaction for a call tree. Port of
/// midnight-js 5's `createUnprovenLedgerCallTx`.
///
/// `calls` runs callees first and the root last. The calls share one
/// intent at a segment drawn at random, as `fromPartsRandomized`
/// places it, so the transactions of several calls merge without their
/// intents colliding. The intent's unshielded offers pay every
/// user-addressed unshielded output any call in the tree claims, per
/// segment, and the shielded offers carry every call's coins, each
/// routed to the segment its transcript claims it in.
///
/// # Errors
///
/// When a transcript claims an output no offer can carry, when the
/// shielded offers cannot be built (see
/// [`zswap_calls_to_segmented_offer`]), or when the offers and the
/// receive claims disagree (see [`assert_receives_match_claims`]).
pub fn create_unproven_ledger_call_tx<R: Rng + CryptoRng>(
    rng: &mut R,
    calls: Vec<AssembledCall<'_>>,
    resolver: &EncryptionPublicKeyResolver,
    network_id: &str,
    ttl: Timestamp,
) -> Result<Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>> {
    let segment = rng.gen_range(FIRST_RANDOM_SEGMENT..u16::MAX);

    let mut guaranteed_outputs = Vec::new();
    let mut fallible_outputs = Vec::new();
    for call in &calls {
        guaranteed_outputs.extend(user_addressed_unshielded_outputs(
            call.prototype.guaranteed_public_transcript.as_ref(),
        )?);
        fallible_outputs.extend(user_addressed_unshielded_outputs(
            call.prototype.fallible_public_transcript.as_ref(),
        )?);
    }

    let contributions: Vec<ZswapCallContribution<'_>> = calls
        .iter()
        .map(|call| ZswapCallContribution {
            contract_address: Some(call.prototype.address),
            zswap_local_state: call.zswap_local_state,
            zswap_chain_state: call.zswap_chain_state,
            partitioned_transcript: (
                call.prototype.guaranteed_public_transcript.as_ref(),
                call.prototype.fallible_public_transcript.as_ref(),
            ),
        })
        .collect();
    let offers = zswap_calls_to_segmented_offer(rng, &contributions, resolver, segment)?;
    let claims: Vec<_> = contributions
        .iter()
        .filter_map(|c| c.contract_address.map(|a| (a, c.partitioned_transcript)))
        .collect();
    assert_receives_match_claims(&claims, &offers)?;

    let intent = Intent::new(
        rng,
        unshielded_offer(guaranteed_outputs),
        unshielded_offer(fallible_outputs),
        calls.into_iter().map(|call| call.prototype).collect(),
        Vec::new(),
        Vec::new(),
        None,
        ttl,
    );
    let intents = moonproof_ledger::storage::storage::HashMap::new().insert(segment, intent);
    let fallible_coins = match offers.fallible {
        Some(offer) => moonproof_ledger::storage::storage::HashMap::new().insert(segment, offer),
        None => moonproof_ledger::storage::storage::HashMap::new(),
    };
    Ok(Transaction::new(
        network_id.to_owned(),
        intents,
        offers.guaranteed,
        fallible_coins,
    ))
}

/// The ledger refuses an offer whose outputs are not sorted, as
/// `UnshieldedOffer.new` sorts them in midnight-js.
fn unshielded_offer(
    mut outputs: Vec<UtxoOutput>,
) -> Option<UnshieldedOffer<Signature, InMemoryDB>> {
    outputs.sort();
    (!outputs.is_empty()).then(|| UnshieldedOffer {
        inputs: Vec::<UtxoSpend>::new().into(),
        outputs: outputs.into(),
        signatures: Vec::<Signature>::new().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_ledger::onchain_runtime::state::{
        ContractMaintenanceAuthority, EntryPointBuf, StateValue,
    };
    use moonproof_ledger::storage::storage::HashMap as StorageHashMap;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    // -----------------------------------------------------------------
    // Intentionally not ported from `utils/ledger-utils.test.ts`:
    //
    // - `toLedgerContractState and fromLedgerContractState are inverses` —
    //   TS-specific JSON-shape conversion. Rust uses typed
    //   `ContractState<InMemoryDB>` end-to-end, so the inverse is a
    //   compile-time invariant.
    // - `UnshieldedOffer.new() preserves owner addresses` (3 tests) —
    //   guard for the upstream ledger crate's owner-address
    //   preservation; the ledger-8 Rust crate already enforces this at
    //   the type level (`UnshieldedOffer` constructor takes typed owner
    //   fields), so the Rust analogue would just re-test upstream
    //   behaviour.
    // - `serializeCoinInfo` / `deserializeCoinInfo` family (in
    //   `utils/zswap-utils.test.ts`) — TS-specific JSON-shape
    //   serialization helpers; the Rust runtime operates on typed
    //   `CoinInfo` values directly and doesn't need a JSON adapter.
    // -----------------------------------------------------------------

    /// The counter fixture's `increment` verifier key for this build's
    /// ledger, as deployed.
    fn fixture_verifier_key() -> Vec<u8> {
        let keys = if moonproof_ledger::ERA == moonproof_ledger::LedgerEra::V9 {
            "keys"
        } else {
            "keys-v2"
        };
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push(format!(
            "test-fixtures/contracts/counter/{keys}/increment.verifier"
        ));
        std::fs::read(p).unwrap()
    }

    fn dummy_contract_state_with_circuit(circuit_id: &str) -> ContractState<InMemoryDB> {
        let vk = fixture_verifier_key();
        let op = moonproof_ledger::contract_operation(Some(
            moonproof_ledger::serialize::tagged_deserialize(&mut vk.as_slice()).unwrap(),
        ));
        let op_key: EntryPointBuf = circuit_id.as_bytes().into();
        ContractState::<InMemoryDB>::new(
            StateValue::Null,
            StorageHashMap::new().insert(op_key, op),
            ContractMaintenanceAuthority::default(),
        )
    }

    #[test]
    fn deploy_over_the_operations_cap_is_refused() {
        let Some(limit) = moonproof_ledger::MAX_CONTRACT_OPERATIONS else {
            return;
        };
        let state_with = |n: u64| {
            let ops = (0..n).fold(StorageHashMap::new(), |ops, i| {
                let key: EntryPointBuf = format!("op{i}").as_bytes().into();
                ops.insert(key, moonproof_ledger::contract_operation(None))
            });
            ContractState::<InMemoryDB>::new(
                StateValue::Null,
                ops,
                ContractMaintenanceAuthority::default(),
            )
        };
        let mut rng = StdRng::seed_from_u64(3);
        assert!(build_contract_deploy(&mut rng, state_with(limit)).is_ok());
        assert!(build_contract_deploy(&mut rng, state_with(limit + 1)).is_err());
    }

    #[test]
    fn ttl_one_hour_advances_exactly_one_hour() {
        let base = Timestamp::from_secs(1_700_000_000);
        let ttl = ttl_one_hour(base);
        assert_eq!(
            ttl,
            base + moonproof_ledger::base_crypto::time::Duration::from_secs(3600)
        );
    }

    /// ports: `utils/ledger-utils.test.ts::unprovenTxFromContractUpdates returns an UnprovenTransaction`
    /// (`build_contract_deploy` is the entry point that produces the
    /// `ContractDeploy` that gets wrapped into the `UnprovenTransaction`
    /// via `Transaction::from_intents`.)
    #[test]
    fn build_contract_deploy_returns_derived_address_matching_deploy() {
        let mut rng = StdRng::seed_from_u64(0xDEAD);
        let state = dummy_contract_state_with_circuit("noop");
        let (deploy, address, returned_state) = build_contract_deploy(&mut rng, state).unwrap();
        assert_eq!(deploy.address(), address);
        // Returned state round-trips through tagged_serialize without
        // loss — the public call site uses the returned state as
        // `initialContractState` in the deploy result.
        let mut bytes = Vec::new();
        moonproof_ledger::serialize::tagged_serialize(&returned_state, &mut bytes).unwrap();
        assert_ne!(bytes, [] as [u8; 0]);
    }

    #[test]
    fn required_operation_finds_declared_circuit() {
        let state = dummy_contract_state_with_circuit("increment");
        let op = required_operation(&state, &CircuitId::new("increment")).unwrap();
        // Default op's debug rep confirms it's a real operation value;
        // the inner `v2` field layout is an upstream impl detail we
        // don't assert on.
        let _ = format!("{op:?}");
    }

    /// ports: `utils/ledger-utils.test.ts::createUnprovenLedgerCallTx throws when circuitId has no registered operation`
    #[test]
    fn required_operation_errors_on_missing_circuit() {
        let state = dummy_contract_state_with_circuit("increment");
        let err = required_operation(&state, &CircuitId::new("missing")).unwrap_err();
        matches!(err, ContractRuntimeError::Provider { .. });
        assert!(format!("{err}").contains("missing"));
    }

    /// ports: `utils/ledger-utils.test.ts::createUnprovenLedgerCallTx returns an UnprovenTransaction`
    /// ports: `utils/ledger-utils.test.ts::toLedgerQueryContext returns a LedgerQueryContext`
    /// ports: `utils/ledger-utils.test.ts::createUnprovenReplaceAuthorityTx returns an UnprovenTransaction`
    /// ports: `utils/ledger-utils.test.ts::createUnprovenRemoveVerifierKeyTx returns an UnprovenTransaction`
    /// (the Rust port is a thin builder over `ContractCallPrototype` —
    /// the maintenance variants share the same prototype-construction
    /// path; their specific assembly is exercised end-to-end by the
    /// submit_*_tx unit + live tests.)
    #[test]
    fn build_contract_call_prototype_populates_all_fields() {
        let state = dummy_contract_state_with_circuit("increment");
        let address = ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput([0x33; 32]));
        let mut rng = StdRng::seed_from_u64(1);
        let rand: moonproof_ledger::transient_crypto::curve::Fr = rng.r#gen();
        let inputs = ContractCallPrototypeInputs {
            contract_address: address,
            circuit_id: CircuitId::new("increment"),
            initial_contract_state: state,
            input: AlignedValue::from(0u8),
            output: AlignedValue::from(0u8),
            public_transcript_ops: Vec::new(),
            private_transcript_outputs: Vec::new(),
            communication_commitment_rand: rand,
            popeq_read_results: Vec::new(),
            ledger_parameters: moonproof_ledger::ledger::structure::INITIAL_PARAMETERS.clone(),
        };
        let prototype = build_contract_call_prototype(inputs).unwrap();
        assert_eq!(prototype.address, address);
        assert_eq!(prototype.entry_point.as_ref(), b"increment");
        let expected_location = if moonproof_ledger::ERA == moonproof_ledger::LedgerEra::V9 {
            format!(
                "contract:{}/increment?vk={}",
                "33".repeat(32),
                hex::encode(crate::key_location::hash_verifier_key(
                    &fixture_verifier_key()
                ))
            )
        } else {
            "increment".to_owned()
        };
        assert_eq!(prototype.key_location.0, expected_location);
    }

    /// A call names its keys by the deployed verifier key, so an
    /// operation without one cannot be called on ledger 9.
    #[test]
    fn a_call_to_an_operation_without_a_verifier_key_is_refused() {
        if moonproof_ledger::ERA != moonproof_ledger::LedgerEra::V9 {
            return;
        }
        let op_key: EntryPointBuf = b"increment".as_slice().into();
        let state = ContractState::<InMemoryDB>::new(
            StateValue::Null,
            StorageHashMap::new().insert(op_key, moonproof_ledger::contract_operation(None)),
            ContractMaintenanceAuthority::default(),
        );
        let mut rng = StdRng::seed_from_u64(1);
        let inputs = ContractCallPrototypeInputs {
            contract_address: ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput(
                [0x33; 32],
            )),
            circuit_id: CircuitId::new("increment"),
            initial_contract_state: state,
            input: AlignedValue::from(0u8),
            output: AlignedValue::from(0u8),
            public_transcript_ops: Vec::new(),
            private_transcript_outputs: Vec::new(),
            communication_commitment_rand: rng.r#gen(),
            popeq_read_results: Vec::new(),
            ledger_parameters: moonproof_ledger::ledger::structure::INITIAL_PARAMETERS.clone(),
        };
        assert!(build_contract_call_prototype(inputs).is_err());
    }

    /// `build_contract_call_prototype` errors when the executable
    /// supplies more `popeq_read_results` than the public transcript
    /// has `Op::Popeq` ops to consume — guards against silent
    /// mismatches.
    #[test]
    fn build_contract_call_prototype_rejects_excess_popeq_results() {
        let state = dummy_contract_state_with_circuit("increment");
        let address = ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput([0x33; 32]));
        let mut rng = StdRng::seed_from_u64(1);
        let rand: moonproof_ledger::transient_crypto::curve::Fr = rng.r#gen();
        let inputs = ContractCallPrototypeInputs {
            contract_address: address,
            circuit_id: CircuitId::new("increment"),
            initial_contract_state: state,
            input: AlignedValue::from(0u8),
            output: AlignedValue::from(0u8),
            public_transcript_ops: Vec::new(),
            private_transcript_outputs: Vec::new(),
            communication_commitment_rand: rand,
            // No Popeq ops in the program but a stray read result.
            popeq_read_results: vec![AlignedValue::from(7u64)],
            ledger_parameters: moonproof_ledger::ledger::structure::INITIAL_PARAMETERS.clone(),
        };
        let err = build_contract_call_prototype(inputs).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("more popeq_read_results"), "{msg}");
    }

    /// `build_contract_call_prototype` errors when the circuit emits
    /// a `Popeq` op but the executable didn't supply a read result —
    /// the caller-visible error is clearer than the implicit
    /// `unreachable!` panic the previous implementation produced.
    #[test]
    fn build_contract_call_prototype_rejects_missing_popeq_result() {
        use moonproof_ledger::onchain_runtime::ops::Op;
        let state = dummy_contract_state_with_circuit("increment");
        let address = ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput([0x33; 32]));
        let mut rng = StdRng::seed_from_u64(1);
        let rand: moonproof_ledger::transient_crypto::curve::Fr = rng.r#gen();
        // Synthesize a single `Op::Popeq` op without a paired read.
        let popeq: Op<ResultModeGather, InMemoryDB> = Op::Popeq {
            cached: false,
            result: (),
        };
        let inputs = ContractCallPrototypeInputs {
            contract_address: address,
            circuit_id: CircuitId::new("increment"),
            initial_contract_state: state,
            input: AlignedValue::from(0u8),
            output: AlignedValue::from(0u8),
            public_transcript_ops: vec![popeq],
            private_transcript_outputs: Vec::new(),
            communication_commitment_rand: rand,
            popeq_read_results: Vec::new(),
            ledger_parameters: moonproof_ledger::ledger::structure::INITIAL_PARAMETERS.clone(),
        };
        let err = build_contract_call_prototype(inputs).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("more Op::Popeq"), "{msg}");
    }

    // -----------------------------------------------------------------
    // `createUnprovenLedgerCallTx` assembly: ports of the
    // `extractUserAddressedOutputs`, unshielded-offer, segment-routing
    // and call-tree suites of `utils/ledger-utils.test.ts`.
    // -----------------------------------------------------------------

    use crate::types::{CoinPublicKey, EncPublicKey};
    use crate::utils::zswap_utils::{create_encryption_public_key_resolver, CompactZswapOutput};
    use moonproof_ledger::base_crypto::cost_model::RunningCost;
    use moonproof_ledger::base_crypto::hash::HashOutput;
    use moonproof_ledger::coin_structure::coin::{
        Commitment, Info as CoinInfo, Nullifier, QualifiedInfo, ShieldedTokenType,
        UnshieldedTokenType, UserAddress,
    };
    use moonproof_ledger::coin_structure::transfer::Recipient;
    use moonproof_ledger::onchain_runtime::context::Effects;

    type UnprovenTransaction =
        Transaction<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>;

    fn address(byte: u8) -> ContractAddress {
        ContractAddress(HashOutput([byte; 32]))
    }

    fn user(byte: u8) -> UserAddress {
        UserAddress(HashOutput([byte; 32]))
    }

    fn unshielded_token() -> UnshieldedTokenType {
        UnshieldedTokenType(HashOutput([0xA5; 32]))
    }

    fn shielded_token() -> ShieldedTokenType {
        ShieldedTokenType(HashOutput([0x5A; 32]))
    }

    fn transcript(effects: Effects<InMemoryDB>) -> Transcript<InMemoryDB> {
        Transcript {
            gas: RunningCost::ZERO,
            effects,
            program: moonproof_ledger::storage::storage::Array::new(),
            version: None,
        }
    }

    fn spends(entries: &[(TokenType, PublicAddress, u128)]) -> Transcript<InMemoryDB> {
        let mut effects = Effects::<InMemoryDB>::default();
        for (token, address, value) in entries {
            effects.claimed_unshielded_spends = effects
                .claimed_unshielded_spends
                .insert(ClaimedUnshieldedSpendsKey(*token, *address), *value);
        }
        transcript(effects)
    }

    fn shielded(
        receives: &[Commitment],
        sends: &[Commitment],
        nullifiers: &[Nullifier],
    ) -> Transcript<InMemoryDB> {
        let mut effects = Effects::<InMemoryDB>::default();
        for c in receives {
            effects.claimed_shielded_receives = effects.claimed_shielded_receives.insert(*c);
        }
        for c in sends {
            effects.claimed_shielded_spends = effects.claimed_shielded_spends.insert(*c);
        }
        for n in nullifiers {
            effects.claimed_nullifiers = effects.claimed_nullifiers.insert(*n);
        }
        transcript(effects)
    }

    fn prototype(
        at: ContractAddress,
        guaranteed: Option<Transcript<InMemoryDB>>,
        fallible: Option<Transcript<InMemoryDB>>,
    ) -> ContractCallPrototype<InMemoryDB> {
        ContractCallPrototype {
            address: at,
            entry_point: b"circuit".as_slice().into(),
            op: moonproof_ledger::contract_operation(None),
            guaranteed_public_transcript: guaranteed,
            fallible_public_transcript: fallible,
            private_transcript_outputs: Vec::new(),
            input: AlignedValue::from(()),
            output: AlignedValue::from(()),
            communication_commitment_rand: Fr::from(0u64),
            key_location: moonproof_ledger::transient_crypto::proofs::KeyLocation(
                std::borrow::Cow::Borrowed("circuit"),
            ),
        }
    }

    fn empty_local_state() -> CompactZswapLocalState {
        CompactZswapLocalState::empty(CoinPublicKey([0x11; 32]))
    }

    fn local_state(
        inputs: Vec<QualifiedInfo>,
        outputs: Vec<CompactZswapOutput>,
    ) -> CompactZswapLocalState {
        CompactZswapLocalState {
            inputs,
            outputs,
            ..empty_local_state()
        }
    }

    fn coin(value: u128, nonce: u8) -> CoinInfo {
        CoinInfo {
            nonce: moonproof_ledger::coin_structure::coin::Nonce(HashOutput([nonce; 32])),
            type_: shielded_token(),
            value,
        }
    }

    fn to_contract(info: CoinInfo, at: ContractAddress) -> CompactZswapOutput {
        CompactZswapOutput {
            coin_info: info,
            recipient: Recipient::Contract(at),
        }
    }

    /// A coin settled on chain for `owner` alone, with `owner`'s view of
    /// the commitment tree and the nullifier spending it.
    fn settled_for(
        owner: ContractAddress,
        value: u128,
        nonce: u8,
    ) -> (ZswapChainState<InMemoryDB>, QualifiedInfo, Nullifier) {
        let info = coin(value, nonce);
        let mut rng = StdRng::seed_from_u64(u64::from(nonce));
        let output =
            moonproof_ledger::zswap::Output::new_contract_owned(&mut rng, &info, None, owner)
                .unwrap();
        let offer =
            moonproof_ledger::zswap::Offer::new(Vec::new(), vec![output], Vec::new()).unwrap();
        let (state, indices) = ZswapChainState::<InMemoryDB>::new()
            .try_apply(&offer, None)
            .unwrap();
        let commitment = info.commitment(&Recipient::Contract(owner));
        let index = *indices.get(&commitment).unwrap();
        let nullifier = info.nullifier(
            &moonproof_ledger::coin_structure::transfer::SenderEvidence::Contract(owner),
        );
        (state, info.qualify(index), nullifier)
    }

    fn assemble(calls: Vec<AssembledCall<'_>>) -> Result<UnprovenTransaction> {
        let resolver = create_encryption_public_key_resolver(
            CoinPublicKey([0x11; 32]),
            crate::utils::zswap_utils::BURN_ENCRYPTION_PUBLIC_KEY,
            None,
        );
        create_unproven_ledger_call_tx(
            &mut StdRng::seed_from_u64(9),
            calls,
            &resolver,
            "local-test",
            Timestamp::from_secs(3_600),
        )
    }

    fn call<'a>(
        prototype: ContractCallPrototype<InMemoryDB>,
        zswap_local_state: &'a CompactZswapLocalState,
        zswap_chain_state: Option<&'a ZswapChainState<InMemoryDB>>,
    ) -> AssembledCall<'a> {
        AssembledCall {
            prototype,
            zswap_local_state,
            zswap_chain_state,
        }
    }

    fn standard(
        tx: &UnprovenTransaction,
    ) -> &moonproof_ledger::ledger::structure::StandardTransaction<
        Signature,
        ProofPreimageMarker,
        PedersenRandomness,
        InMemoryDB,
    > {
        match tx {
            Transaction::Standard(stx) => stx,
            other @ Transaction::ClaimRewards(_) => {
                panic!("expected a standard transaction, got {other:?}")
            }
        }
    }

    fn only_intent(
        tx: &UnprovenTransaction,
    ) -> (
        u16,
        Intent<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB>,
    ) {
        let stx = standard(tx);
        assert_eq!(stx.intents.size(), 1);
        let entry = stx.intents.iter().next().unwrap();
        (*entry.0, (*entry.1).clone())
    }

    fn outputs_of(offer: Option<&UnshieldedOffer<Signature, InMemoryDB>>) -> Vec<UtxoOutput> {
        offer.map_or_else(Vec::new, |o| Vec::from(&o.outputs))
    }

    fn guaranteed_commitments(tx: &UnprovenTransaction) -> Vec<Commitment> {
        standard(tx)
            .guaranteed_coins
            .as_ref()
            .map_or_else(Vec::new, |o| {
                o.outputs.iter().map(|out| out.coin_com).collect()
            })
    }

    fn guaranteed_nullifiers(tx: &UnprovenTransaction) -> Vec<Nullifier> {
        standard(tx)
            .guaranteed_coins
            .as_ref()
            .map_or_else(Vec::new, |o| {
                o.inputs.iter().map(|inp| inp.nullifier).collect()
            })
    }

    fn fallible_offer(
        tx: &UnprovenTransaction,
    ) -> Option<
        moonproof_ledger::zswap::Offer<
            moonproof_ledger::transient_crypto::proofs::ProofPreimage,
            InMemoryDB,
        >,
    > {
        let stx = standard(tx);
        assert!(stx.fallible_coins.size() <= 1);
        stx.fallible_coins
            .iter()
            .next()
            .map(|entry| (*entry.1).clone())
    }

    /// ports: `ledger-utils.test.ts::extractUserAddressedOutputs::returns empty array when transcript is undefined`
    #[test]
    fn user_outputs_of_no_transcript_are_empty() {
        assert_eq!(
            user_addressed_unshielded_outputs(None).unwrap(),
            [] as [UtxoOutput; 0]
        );
    }

    /// ports: `ledger-utils.test.ts::extractUserAddressedOutputs::returns empty array when claimedUnshieldedSpends is empty`
    #[test]
    fn user_outputs_of_no_spends_are_empty() {
        let t = spends(&[]);
        assert_eq!(
            user_addressed_unshielded_outputs(Some(&t)).unwrap(),
            [] as [UtxoOutput; 0]
        );
    }

    /// ports: `ledger-utils.test.ts::extractUserAddressedOutputs::returns output for user-addressed unshielded token spend`
    #[test]
    fn a_user_addressed_unshielded_spend_is_an_output() {
        let t = spends(&[(
            TokenType::Unshielded(unshielded_token()),
            PublicAddress::User(user(1)),
            100,
        )]);
        assert_eq!(
            user_addressed_unshielded_outputs(Some(&t)).unwrap(),
            vec![UtxoOutput {
                value: 100,
                owner: user(1),
                type_: unshielded_token(),
            }]
        );
    }

    /// ports: `ledger-utils.test.ts::extractUserAddressedOutputs::returns output for user-addressed shielded token spend`
    ///
    /// midnight-js emits an output whose type is the shielded token's raw
    /// bytes; the ledger matches a user-addressed claim only against
    /// unshielded outputs, so that transaction never verifies. The port
    /// refuses it instead.
    #[test]
    fn a_user_addressed_shielded_spend_is_refused() {
        let t = spends(&[(
            TokenType::Shielded(shielded_token()),
            PublicAddress::User(user(2)),
            50,
        )]);
        let err = user_addressed_unshielded_outputs(Some(&t)).unwrap_err();
        assert!(format!("{err}").contains("shielded token"), "{err}");
    }

    /// ports: `ledger-utils.test.ts::extractUserAddressedOutputs::filters out contract-addressed spends`
    #[test]
    fn contract_addressed_spends_are_not_user_outputs() {
        let t = spends(&[(
            TokenType::Unshielded(unshielded_token()),
            PublicAddress::Contract(address(3)),
            100,
        )]);
        assert_eq!(
            user_addressed_unshielded_outputs(Some(&t)).unwrap(),
            [] as [UtxoOutput; 0]
        );
    }

    /// ports: `ledger-utils.test.ts::extractUserAddressedOutputs::filters out dust token spends even for user addresses`
    #[test]
    fn dust_spends_are_not_user_outputs() {
        let t = spends(&[(TokenType::Dust, PublicAddress::User(user(1)), 100)]);
        assert_eq!(
            user_addressed_unshielded_outputs(Some(&t)).unwrap(),
            [] as [UtxoOutput; 0]
        );
    }

    /// ports: `ledger-utils.test.ts::extractUserAddressedOutputs::returns only user-addressed non-dust outputs from mixed spends`
    #[test]
    fn mixed_spends_keep_only_user_addressed_unshielded_ones() {
        let t = spends(&[
            (
                TokenType::Unshielded(unshielded_token()),
                PublicAddress::User(user(1)),
                100,
            ),
            (
                TokenType::Unshielded(unshielded_token()),
                PublicAddress::Contract(address(3)),
                300,
            ),
            (TokenType::Dust, PublicAddress::User(user(1)), 400),
        ]);
        assert_eq!(
            user_addressed_unshielded_outputs(Some(&t)).unwrap(),
            vec![UtxoOutput {
                value: 100,
                owner: user(1),
                type_: unshielded_token(),
            }]
        );
    }

    fn user_spend(owner: UserAddress, value: u128) -> Transcript<InMemoryDB> {
        spends(&[(
            TokenType::Unshielded(unshielded_token()),
            PublicAddress::User(owner),
            value,
        )])
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx unshielded offers::does not attach unshielded offers when transcripts are undefined`
    #[test]
    fn no_transcripts_attach_no_unshielded_offers() {
        let state = empty_local_state();
        let tx = assemble(vec![call(prototype(address(1), None, None), &state, None)]).unwrap();
        let (_, intent) = only_intent(&tx);
        assert!(intent.guaranteed_unshielded_offer.is_none());
        assert!(intent.fallible_unshielded_offer.is_none());
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx unshielded offers::attaches guaranteedUnshieldedOffer when guaranteed transcript has user-addressed spends`
    #[test]
    fn a_guaranteed_user_spend_attaches_a_guaranteed_offer() {
        let state = empty_local_state();
        let tx = assemble(vec![call(
            prototype(address(1), Some(user_spend(user(1), 500)), None),
            &state,
            None,
        )])
        .unwrap();
        let (_, intent) = only_intent(&tx);
        assert_eq!(
            outputs_of(intent.guaranteed_unshielded_offer.as_deref()),
            vec![UtxoOutput {
                value: 500,
                owner: user(1),
                type_: unshielded_token(),
            }]
        );
        assert!(intent.fallible_unshielded_offer.is_none());
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx unshielded offers::attaches fallibleUnshieldedOffer when fallible transcript has user-addressed spends`
    #[test]
    fn a_fallible_user_spend_attaches_a_fallible_offer() {
        let state = empty_local_state();
        let tx = assemble(vec![call(
            prototype(
                address(1),
                Some(spends(&[])),
                Some(user_spend(user(2), 300)),
            ),
            &state,
            None,
        )])
        .unwrap();
        let (_, intent) = only_intent(&tx);
        assert!(intent.guaranteed_unshielded_offer.is_none());
        assert_eq!(
            outputs_of(intent.fallible_unshielded_offer.as_deref()),
            vec![UtxoOutput {
                value: 300,
                owner: user(2),
                type_: unshielded_token(),
            }]
        );
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx unshielded offers::does not attach unshielded offers when only contract-addressed spends exist`
    #[test]
    fn contract_addressed_spends_attach_no_offer() {
        let state = empty_local_state();
        let to_contract = spends(&[(
            TokenType::Unshielded(unshielded_token()),
            PublicAddress::Contract(address(9)),
            100,
        )]);
        let tx = assemble(vec![call(
            prototype(address(1), Some(to_contract), None),
            &state,
            None,
        )])
        .unwrap();
        let (_, intent) = only_intent(&tx);
        assert!(intent.guaranteed_unshielded_offer.is_none());
        assert!(intent.fallible_unshielded_offer.is_none());
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx unshielded offers::attaches offers to both guaranteed and fallible when both have user-addressed spends`
    #[test]
    fn both_segments_get_their_own_offer() {
        let state = empty_local_state();
        let tx = assemble(vec![call(
            prototype(
                address(1),
                Some(user_spend(user(1), 100)),
                Some(user_spend(user(2), 200)),
            ),
            &state,
            None,
        )])
        .unwrap();
        let (_, intent) = only_intent(&tx);
        assert_eq!(
            outputs_of(intent.guaranteed_unshielded_offer.as_deref()).len(),
            1
        );
        assert_eq!(
            outputs_of(intent.fallible_unshielded_offer.as_deref())[0].owner,
            user(2)
        );
    }

    /// Two calls, callee first and root last, as the trace orders them.
    fn two_call_tree(
        callee: (
            Option<Transcript<InMemoryDB>>,
            Option<Transcript<InMemoryDB>>,
        ),
        root: (
            Option<Transcript<InMemoryDB>>,
            Option<Transcript<InMemoryDB>>,
        ),
    ) -> Intent<Signature, ProofPreimageMarker, PedersenRandomness, InMemoryDB> {
        let state = empty_local_state();
        let tx = assemble(vec![
            call(prototype(address(2), callee.0, callee.1), &state, None),
            call(prototype(address(1), root.0, root.1), &state, None),
        ])
        .unwrap();
        only_intent(&tx).1
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx aggregates unshielded outputs across all calls::attaches a guaranteed offer for a callee-only spend, which the root call does not carry`
    #[test]
    fn a_callee_only_guaranteed_spend_reaches_the_offer() {
        let intent = two_call_tree(
            (Some(user_spend(user(4), 100)), None),
            (Some(spends(&[])), None),
        );
        assert_eq!(
            outputs_of(intent.guaranteed_unshielded_offer.as_deref()),
            vec![UtxoOutput {
                value: 100,
                owner: user(4),
                type_: unshielded_token(),
            }]
        );
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx aggregates unshielded outputs across all calls::attaches a fallible offer for a callee-only spend, which the root call does not carry`
    #[test]
    fn a_callee_only_fallible_spend_reaches_the_offer() {
        let intent = two_call_tree(
            (Some(spends(&[])), Some(user_spend(user(4), 250))),
            (Some(spends(&[])), None),
        );
        assert!(intent.guaranteed_unshielded_offer.is_none());
        assert_eq!(
            outputs_of(intent.fallible_unshielded_offer.as_deref())[0].value,
            250
        );
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx aggregates unshielded outputs across all calls::aggregates spends from the callee and the root into one guaranteed offer`
    #[test]
    fn callee_and_root_spends_share_one_offer_sorted() {
        let intent = two_call_tree(
            (Some(user_spend(user(7), 100)), None),
            (Some(user_spend(user(3), 200)), None),
        );
        let outputs = outputs_of(intent.guaranteed_unshielded_offer.as_deref());
        assert_eq!(outputs.len(), 2);
        assert!(outputs.is_sorted(), "{outputs:?}");
        assert!(outputs.iter().any(|o| o.owner == user(7) && o.value == 100));
        assert!(outputs.iter().any(|o| o.owner == user(3) && o.value == 200));
    }

    /// Several calls in one scope merge without colliding: each lands in
    /// a segment of its own, never 0 (guaranteed) or 1.
    #[test]
    fn each_call_takes_a_random_segment_so_calls_merge() {
        let state = empty_local_state();
        let resolver = create_encryption_public_key_resolver(
            CoinPublicKey([0x11; 32]),
            EncPublicKey([0u8; 32]),
            None,
        );
        let mut rng = StdRng::seed_from_u64(41);
        let mut build = || {
            create_unproven_ledger_call_tx(
                &mut rng,
                vec![call(prototype(address(1), None, None), &state, None)],
                &resolver,
                "local-test",
                Timestamp::from_secs(3_600),
            )
            .unwrap()
        };
        let first = build();
        let second = build();
        let (a, _) = only_intent(&first);
        let (b, _) = only_intent(&second);
        assert!(a >= FIRST_RANDOM_SEGMENT && b >= FIRST_RANDOM_SEGMENT);
        assert_ne!(a, b);
        let merged = first.merge(&second).expect("two calls merge");
        assert_eq!(standard(&merged).intents.size(), 2);
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx shielded segment routing::routes a user-bound shielded output from a fallible op into the fallible Zswap offer`
    #[test]
    fn a_fallibly_claimed_user_output_goes_to_the_fallible_offer() {
        let wallet = CoinPublicKey([0x11; 32]);
        let info = coin(4967, 1);
        let commitment = info.commitment(&Recipient::User(
            moonproof_ledger::coin_structure::coin::PublicKey(HashOutput(wallet.0)),
        ));
        let state = local_state(
            Vec::new(),
            vec![CompactZswapOutput {
                coin_info: info,
                recipient: Recipient::User(moonproof_ledger::coin_structure::coin::PublicKey(
                    HashOutput(wallet.0),
                )),
            }],
        );
        let tx = assemble(vec![call(
            prototype(
                address(1),
                Some(shielded(&[], &[], &[])),
                Some(shielded(&[], &[commitment], &[])),
            ),
            &state,
            None,
        )])
        .unwrap();
        let (segment, _) = only_intent(&tx);
        let stx = standard(&tx);
        assert!(stx.guaranteed_coins.is_none());
        assert!(stx.fallible_coins.get(&segment).is_some());
        let fallible = fallible_offer(&tx).unwrap();
        assert_eq!(
            fallible
                .outputs
                .iter()
                .map(|o| o.coin_com)
                .collect::<Vec<_>>(),
            vec![commitment]
        );
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx shielded segment routing::keeps a guaranteed-segment user-bound output in the guaranteed offer`
    #[test]
    fn a_guaranteed_user_output_stays_guaranteed() {
        let wallet = moonproof_ledger::coin_structure::coin::PublicKey(HashOutput([0x11; 32]));
        let info = coin(100, 2);
        let commitment = info.commitment(&Recipient::User(wallet));
        let state = local_state(
            Vec::new(),
            vec![CompactZswapOutput {
                coin_info: info,
                recipient: Recipient::User(wallet),
            }],
        );
        let tx = assemble(vec![call(
            prototype(address(1), Some(shielded(&[], &[commitment], &[])), None),
            &state,
            None,
        )])
        .unwrap();
        assert_eq!(guaranteed_commitments(&tx), vec![commitment]);
        assert!(fallible_offer(&tx).is_none());
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx shielded segment routing::routes a wallet-owned input into the fallible offer when its nullifier is in fallible claimedNullifiers (regression #876)`
    #[test]
    fn a_fallibly_claimed_input_goes_to_the_fallible_offer() {
        let owner = address(1);
        let (chain, qcoin, nullifier) = settled_for(owner, 500, 3);
        let state = local_state(vec![qcoin], Vec::new());
        let tx = assemble(vec![call(
            prototype(
                owner,
                Some(shielded(&[], &[], &[])),
                Some(shielded(&[], &[], &[nullifier])),
            ),
            &state,
            Some(&chain),
        )])
        .unwrap();
        assert!(standard(&tx).guaranteed_coins.is_none());
        let fallible = fallible_offer(&tx).unwrap();
        assert_eq!(
            fallible
                .inputs
                .iter()
                .map(|i| i.nullifier)
                .collect::<Vec<_>>(),
            vec![nullifier]
        );
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx shielded segment routing::pairs a same-coin input and contract-owned output into a fallible-segment transient`
    #[test]
    fn a_respent_contract_coin_becomes_a_fallible_transient() {
        let owner = address(1);
        let (chain, qcoin, nullifier) = settled_for(owner, 1000, 4);
        let info = CoinInfo::from(&qcoin);
        let commitment = info.commitment(&Recipient::Contract(owner));
        let state = local_state(vec![qcoin], vec![to_contract(info, owner)]);
        let tx = assemble(vec![call(
            prototype(
                owner,
                Some(shielded(&[], &[], &[])),
                Some(shielded(&[commitment], &[], &[nullifier])),
            ),
            &state,
            Some(&chain),
        )])
        .unwrap();
        let fallible = fallible_offer(&tx).unwrap();
        assert_eq!(fallible.inputs.len(), 0);
        assert_eq!(fallible.outputs.len(), 0);
        let transients: Vec<_> = fallible.transient.iter().collect();
        assert_eq!(transients.len(), 1);
        assert_eq!(transients[0].nullifier, nullifier);
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx across a call tree, each call with its own Zswap states::builds a callee's spend against the callee's own chain state, not the root's`
    #[test]
    fn a_callee_spends_against_its_own_chain_state() {
        let callee = address(2);
        let (chain, qcoin, nullifier) = settled_for(callee, 1000, 5);
        let callee_state = local_state(vec![qcoin], Vec::new());
        let root_state = empty_local_state();
        let tx = assemble(vec![
            call(
                prototype(callee, Some(shielded(&[], &[], &[nullifier])), None),
                &callee_state,
                Some(&chain),
            ),
            call(
                prototype(address(1), Some(shielded(&[], &[], &[])), None),
                &root_state,
                None,
            ),
        ])
        .unwrap();
        assert_eq!(guaranteed_nullifiers(&tx), vec![nullifier]);
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx across a call tree, each call with its own Zswap states::resolves the chain state of the deepest callee in A -> B -> C`
    #[test]
    fn the_deepest_callee_spends_and_a_middle_callee_receives() {
        let (a, b, c) = (address(1), address(2), address(3));
        let (chain, qcoin, nullifier) = settled_for(c, 1000, 6);
        let received = coin(50, 7);
        let received_commitment = received.commitment(&Recipient::Contract(b));
        let c_state = local_state(vec![qcoin], Vec::new());
        let b_state = local_state(Vec::new(), vec![to_contract(received, b)]);
        let a_state = empty_local_state();
        let tx = assemble(vec![
            call(
                prototype(c, Some(shielded(&[], &[], &[nullifier])), None),
                &c_state,
                Some(&chain),
            ),
            call(
                prototype(b, Some(shielded(&[received_commitment], &[], &[])), None),
                &b_state,
                None,
            ),
            call(
                prototype(a, Some(shielded(&[], &[], &[])), None),
                &a_state,
                None,
            ),
        ])
        .unwrap();
        assert_eq!(guaranteed_nullifiers(&tx), vec![nullifier]);
        assert_eq!(guaranteed_commitments(&tx), vec![received_commitment]);
    }

    /// ports: `ledger-utils.test.ts::createUnprovenLedgerCallTx across a call tree, each call with its own Zswap states::keeps both calls of a callee reached from two parents`
    #[test]
    fn a_callee_reached_twice_keeps_both_calls_coins() {
        let (a, b, c) = (address(1), address(2), address(3));
        let (chain, qcoin, nullifier) = settled_for(b, 1000, 8);
        let received = coin(50, 9);
        let received_commitment = received.commitment(&Recipient::Contract(b));
        let first_b = local_state(vec![qcoin], Vec::new());
        let second_b = local_state(Vec::new(), vec![to_contract(received, b)]);
        let empty = empty_local_state();
        let tx = assemble(vec![
            call(
                prototype(b, Some(shielded(&[], &[], &[nullifier])), None),
                &first_b,
                Some(&chain),
            ),
            call(
                prototype(c, Some(shielded(&[], &[], &[])), None),
                &empty,
                None,
            ),
            call(
                prototype(b, Some(shielded(&[received_commitment], &[], &[])), None),
                &second_b,
                None,
            ),
            call(
                prototype(a, Some(shielded(&[], &[], &[])), None),
                &empty,
                None,
            ),
        ])
        .unwrap();
        assert_eq!(guaranteed_nullifiers(&tx), vec![nullifier]);
        assert_eq!(guaranteed_commitments(&tx), vec![received_commitment]);
    }

    /// A callee's coins split between the offers by its own transcript,
    /// as the root's do: a callee receiving one coin guaranteed and one
    /// fallibly puts each in its own offer.
    #[test]
    fn a_callees_coins_split_between_guaranteed_and_fallible() {
        let callee = address(2);
        let guaranteed_coin = coin(10, 10);
        let fallible_coin = coin(20, 11);
        let g = guaranteed_coin.commitment(&Recipient::Contract(callee));
        let f = fallible_coin.commitment(&Recipient::Contract(callee));
        let callee_state = local_state(
            Vec::new(),
            vec![
                to_contract(guaranteed_coin, callee),
                to_contract(fallible_coin, callee),
            ],
        );
        let root_state = empty_local_state();
        let tx = assemble(vec![
            call(
                prototype(
                    callee,
                    Some(shielded(&[g], &[], &[])),
                    Some(shielded(&[f], &[], &[])),
                ),
                &callee_state,
                None,
            ),
            call(
                prototype(address(1), Some(shielded(&[], &[], &[])), None),
                &root_state,
                None,
            ),
        ])
        .unwrap();
        assert_eq!(guaranteed_commitments(&tx), vec![g]);
        let fallible = fallible_offer(&tx).unwrap();
        assert_eq!(
            fallible
                .outputs
                .iter()
                .map(|o| o.coin_com)
                .collect::<Vec<_>>(),
            vec![f]
        );
    }

    /// ports: `ledger-utils.test.ts::refuses offers and receive claims that disagree, before proving::accepts a coin one call sends and the callee claims as received`
    #[test]
    fn a_coin_sent_and_received_in_the_tree_is_one_output() {
        let (root, callee) = (address(1), address(2));
        let info = coin(50, 12);
        let commitment = info.commitment(&Recipient::Contract(callee));
        let callee_state = local_state(Vec::new(), vec![to_contract(info, callee)]);
        let root_state = local_state(Vec::new(), vec![to_contract(info, callee)]);
        let tx = assemble(vec![
            call(
                prototype(callee, Some(shielded(&[commitment], &[], &[])), None),
                &callee_state,
                None,
            ),
            call(
                prototype(root, Some(shielded(&[], &[commitment], &[])), None),
                &root_state,
                None,
            ),
        ])
        .unwrap();
        assert_eq!(guaranteed_commitments(&tx), vec![commitment]);
    }

    fn mismatch(calls: Vec<AssembledCall<'_>>) -> String {
        format!("{}", assemble(calls).unwrap_err())
    }

    fn claim_key(segment: u8, commitment: Commitment, at: ContractAddress) -> String {
        format!(
            "segment {segment} / {} / {}",
            hex::encode(commitment.0 .0),
            moonproof_runtime::state::contract_address_to_hex(&at)
        )
    }

    /// ports: `ledger-utils.test.ts::refuses offers and receive claims that disagree, before proving::refuses a contract-addressed coin no call claims`
    #[test]
    fn an_unclaimed_contract_coin_is_refused() {
        let (root, callee) = (address(1), address(2));
        let info = coin(50, 13);
        let commitment = info.commitment(&Recipient::Contract(callee));
        let root_state = local_state(Vec::new(), vec![to_contract(info, callee)]);
        let empty = empty_local_state();
        let message = mismatch(vec![
            call(
                prototype(callee, Some(shielded(&[], &[], &[])), None),
                &empty,
                None,
            ),
            call(
                prototype(root, Some(shielded(&[], &[commitment], &[])), None),
                &root_state,
                None,
            ),
        ]);
        assert!(
            message.contains(&format!(
                "{}: offered 1, claimed 0",
                claim_key(0, commitment, callee)
            )),
            "{message}"
        );
    }

    /// ports: `ledger-utils.test.ts::refuses offers and receive claims that disagree, before proving::refuses a receive claim no offer carries`
    #[test]
    fn a_receive_claim_without_an_offer_is_refused() {
        let (root, callee) = (address(1), address(2));
        let commitment = coin(50, 14).commitment(&Recipient::Contract(callee));
        let empty = empty_local_state();
        let message = mismatch(vec![
            call(
                prototype(callee, Some(shielded(&[commitment], &[], &[])), None),
                &empty,
                None,
            ),
            call(
                prototype(root, Some(shielded(&[], &[], &[])), None),
                &empty,
                None,
            ),
        ]);
        assert!(
            message.contains(&format!(
                "{}: offered 0, claimed 1",
                claim_key(0, commitment, callee)
            )),
            "{message}"
        );
    }

    /// ports: `ledger-utils.test.ts::refuses offers and receive claims that disagree, before proving::refuses one coin claimed as received by two calls`
    #[test]
    fn a_coin_claimed_twice_is_refused() {
        let (root, callee) = (address(1), address(2));
        let info = coin(50, 15);
        let commitment = info.commitment(&Recipient::Contract(callee));
        let callee_state = local_state(Vec::new(), vec![to_contract(info, callee)]);
        let empty = empty_local_state();
        let message = mismatch(vec![
            call(
                prototype(callee, Some(shielded(&[commitment], &[], &[])), None),
                &callee_state,
                None,
            ),
            call(
                prototype(callee, Some(shielded(&[commitment], &[], &[])), None),
                &empty,
                None,
            ),
            call(
                prototype(root, Some(shielded(&[], &[], &[])), None),
                &empty,
                None,
            ),
        ]);
        assert!(
            message.contains(&format!(
                "{}: offered 1, claimed 2",
                claim_key(0, commitment, callee)
            )),
            "{message}"
        );
    }

    /// ports: `ledger-utils.test.ts::refuses offers and receive claims that disagree, before proving::refuses a coin offered in the guaranteed segment but claimed in the fallible one`
    #[test]
    fn a_coin_offered_and_claimed_in_different_segments_is_refused() {
        let (root, callee) = (address(1), address(2));
        let info = coin(50, 16);
        let commitment = info.commitment(&Recipient::Contract(callee));
        let root_state = local_state(Vec::new(), vec![to_contract(info, callee)]);
        let empty = empty_local_state();
        let message = mismatch(vec![
            call(
                prototype(
                    callee,
                    Some(shielded(&[], &[], &[])),
                    Some(shielded(&[commitment], &[], &[])),
                ),
                &empty,
                None,
            ),
            call(
                prototype(root, Some(shielded(&[], &[commitment], &[])), None),
                &root_state,
                None,
            ),
        ]);
        assert!(
            message.contains(&format!(
                "{}: offered 1, claimed 0",
                claim_key(0, commitment, callee)
            )),
            "{message}"
        );
        assert!(
            message.contains(&format!(
                "{}: offered 0, claimed 1",
                claim_key(1, commitment, callee)
            )),
            "{message}"
        );
    }
}
