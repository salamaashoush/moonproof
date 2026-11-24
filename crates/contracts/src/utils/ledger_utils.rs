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
use moonproof_ledger::signatures::Signature;
use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::construct::{partition_transcripts, ContractCallPrototype, PreTranscript};
use moonproof_ledger::ledger::structure::{
    ContractDeploy, Intent, LedgerParameters, MaintenanceUpdate, ProofPreimageMarker,
};
use moonproof_ledger::onchain_runtime::communication_commitment;
use moonproof_ledger::onchain_runtime::context::QueryContext;
use moonproof_ledger::onchain_runtime::ops::Op;
use moonproof_ledger::onchain_runtime::result_mode::{ResultModeGather, ResultModeVerify};
use moonproof_ledger::onchain_runtime::state::{ContractOperation, ContractState};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::transient_crypto::commitment::PedersenRandomness;
use moonproof_ledger::transient_crypto::curve::Fr;
use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, Result};
use crate::types::CircuitId;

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
    let key: moonproof_ledger::onchain_runtime::state::EntryPointBuf = circuit_id.as_str().as_bytes().into();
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
    build_contract_call_prototypes(vec![call], &ledger_parameters)?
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
    // - `extractUserAddressedOutputs` family (5 tests) and
    //   `createUnprovenLedgerCallTx unshielded offers` family (4 tests)
    //   — exercise circuits that emit user-addressed unshielded
    //   outputs. Out of current Rust runtime scope; no `MintExecutable`-
    //   shaped contract emits unshielded outputs, and the runtime
    //   doesn't currently wire `claimedUnshieldedSpends` extraction
    //   through the call-tx pipeline. Tracked as future work in
    //   HANDOVER.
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

    /// ports: utils/ledger-utils.test.ts::unprovenTxFromContractUpdates returns an UnprovenTransaction
    /// (build_contract_deploy is the entry point that produces the
    /// ContractDeploy that gets wrapped into the UnprovenTransaction
    /// via Transaction::from_intents.)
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
        assert!(!bytes.is_empty());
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

    /// ports: utils/ledger-utils.test.ts::createUnprovenLedgerCallTx throws when circuitId has no registered operation
    #[test]
    fn required_operation_errors_on_missing_circuit() {
        let state = dummy_contract_state_with_circuit("increment");
        let err = required_operation(&state, &CircuitId::new("missing")).unwrap_err();
        matches!(err, ContractRuntimeError::Provider { .. });
        assert!(format!("{err}").contains("missing"));
    }

    /// ports: utils/ledger-utils.test.ts::createUnprovenLedgerCallTx returns an UnprovenTransaction
    /// ports: utils/ledger-utils.test.ts::toLedgerQueryContext returns a LedgerQueryContext
    /// ports: utils/ledger-utils.test.ts::createUnprovenReplaceAuthorityTx returns an UnprovenTransaction
    /// ports: utils/ledger-utils.test.ts::createUnprovenRemoveVerifierKeyTx returns an UnprovenTransaction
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
}
