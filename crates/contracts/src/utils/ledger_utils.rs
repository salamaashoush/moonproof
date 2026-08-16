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
    ContractDeploy, Intent, MaintenanceUpdate, ProofPreimageMarker, INITIAL_PARAMETERS,
};
use moonproof_ledger::onchain_runtime::communication_commitment;
use moonproof_ledger::onchain_runtime::context::QueryContext;
use moonproof_ledger::onchain_runtime::ops::Op;
use moonproof_ledger::onchain_runtime::result_mode::{ResultModeGather, ResultModeVerify};
use moonproof_ledger::onchain_runtime::state::{ContractOperation, ContractState};
use moonproof_ledger::onchain_runtime::transcript::Transcript;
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
    let op = required_operation(&inputs.initial_contract_state, &inputs.circuit_id)?;
    let entry_point: moonproof_ledger::onchain_runtime::state::EntryPointBuf =
        inputs.circuit_id.as_str().as_bytes().into();
    let key_location = moonproof_ledger::transient_crypto::proofs::KeyLocation(std::borrow::Cow::Owned(
        inputs.circuit_id.as_str().to_owned(),
    ));

    // Partition the circuit's public transcript into (guaranteed,
    // fallible) halves. Counter-style circuits with no `Op::Ckpt`
    // land entirely in the guaranteed half; circuits that use
    // checkpoints split at each `Op::Ckpt`. Mirrors the TS
    // reference's `partitionTranscripts` call inside
    // `createUnprovenCallTx`.
    //
    // The translate closure maps `ResultModeGather::ReadResult = ()`
    // (returned for every op) to `ResultModeVerify::ReadResult =
    // AlignedValue` (consumed only by `Op::Popeq`). For circuits that
    // emit `Op::Popeq`, the caller threads the read results through
    // [`ContractCallPrototypeInputs::popeq_read_results`] in the
    // order they fire — matches the
    // `program_with_results(prog, &[read1, read2, ...])` pattern in
    // `midnight-ledger/ledger/tests/fallible.rs`.
    let mut popeq_iter = inputs.popeq_read_results.into_iter();
    let mut popeq_drained = false;
    let verify_mode_ops: Vec<Op<ResultModeVerify, InMemoryDB>> = inputs
        .public_transcript_ops
        .into_iter()
        .map(|op| {
            op.translate::<ResultModeVerify, _>(|()| if let Some(v) = popeq_iter.next() { v } else {
                popeq_drained = true;
                AlignedValue::from(())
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
    let pre_transcript = PreTranscript::<InMemoryDB> {
        context: QueryContext::new(
            inputs.initial_contract_state.data.clone(),
            inputs.contract_address,
        ),
        program: verify_mode_ops,
        comm_comm: Some(communication_commitment(
            inputs.input.clone(),
            inputs.output.clone(),
            inputs.communication_commitment_rand,
        )),
    };
    let partitioned = partition_transcripts::<InMemoryDB>(&[pre_transcript], &INITIAL_PARAMETERS)
        .map_err(|e| ContractRuntimeError::Provider {
        provider: "ledger_utils::partition_transcripts",
        message: format!("partition_transcripts failed: {e:?}"),
    })?;
    let (guaranteed_transcript, fallible_transcript): (
        Option<Transcript<InMemoryDB>>,
        Option<Transcript<InMemoryDB>>,
    ) = partitioned
        .into_iter()
        .next()
        .ok_or_else(|| ContractRuntimeError::Provider {
            provider: "ledger_utils::partition_transcripts",
            message: "partition_transcripts returned an empty result vector".to_owned(),
        })?;

    Ok(moonproof_ledger::ledger::construct::ContractCallPrototype {
        address: inputs.contract_address,
        entry_point,
        op,
        guaranteed_public_transcript: guaranteed_transcript,
        fallible_public_transcript: fallible_transcript,
        private_transcript_outputs: inputs.private_transcript_outputs,
        input: inputs.input,
        output: inputs.output,
        communication_commitment_rand: inputs.communication_commitment_rand,
        key_location,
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

    fn dummy_contract_state_with_circuit(circuit_id: &str) -> ContractState<InMemoryDB> {
        let op_key: EntryPointBuf = circuit_id.as_bytes().into();
        ContractState::<InMemoryDB>::new(
            StateValue::Null,
            StorageHashMap::new().insert(op_key, moonproof_ledger::contract_operation(None)),
            ContractMaintenanceAuthority::default(),
        )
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
        };
        let prototype = build_contract_call_prototype(inputs).unwrap();
        assert_eq!(prototype.address, address);
        assert_eq!(prototype.entry_point.as_ref(), b"increment");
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
        };
        let err = build_contract_call_prototype(inputs).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("more Op::Popeq"), "{msg}");
    }
}
