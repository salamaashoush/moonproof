//! [`RegistryExecutable`] — Rust-native `ContractExecutable` impl for
//! the registry fixture under `crates/test-fixtures/contracts/registry/`.
//!
//! The registry contract exposes a single `incrementBy(amount):
//! Uint<64>` circuit that:
//!
//! 1. Reads a private witness `localCount(): Uint<64>` (the wallet-side
//!    counter we hold off-chain).
//! 2. Advances the on-chain `round: Counter` by `amount`.
//! 3. Returns the witness-observed value.
//!
//! Compact source lives at
//! `crates/test-fixtures/contracts/registry/registry.compact`.
//!
//! # Why this contract exists
//!
//! `CounterExecutable` proves the deploy-and-call pipeline works for a
//! stateless contract (no witnesses, no private state). `MintExecutable`
//! adds the shielded-coin output side. `RegistryExecutable` is the
//! third axis: a contract that **reads from caller-held private state**
//! via a witness, and whose `PrivateState` rotates across calls. Every
//! piece of the runtime's private-state machinery is exercised here:
//!
//! - `ContractExecutable::PrivateState = u64` instead of `()`.
//! - `initialize` returns a non-zero initial private state (we seed it
//!   to 0 — same convention as the on-chain `round` field).
//! - `execute_circuit` reads `ctx.private_state`, emits one private-
//!   transcript output (the witness's u64 return value), runs the public
//!   `idx + addi + ins` op sequence to advance the on-chain counter,
//!   and returns `next_private_state = current + 1` so each call
//!   observes the previous wallet-side count.
//! - `submit_call_tx`'s `PrivateStateSerializer<u64>` closure fires on
//!   `SucceedEntirely` and persists the rotated state — the next call
//!   then reads that persisted value back via the private-state
//!   provider.
//!
//! # VM op sequences
//!
//! Hand-written to match what `compactc` emits in
//! `registry.compact`'s `_incrementBy_0` body. The witness call
//! itself (`_localCount_0`) emits **no** public ops — it pushes one
//! entry to `partialProofData.privateTranscriptOutputs` and rotates
//! `context.currentPrivateState` to whatever the witness function
//! returns. The three public ops that follow are identical in shape
//! to the counter's `increment` (they advance the same `round:
//! Counter` ledger field), differing only in the `addi` immediate
//! (the runtime amount, not the literal 1).
//!
//! Constructor ops are byte-identical to the counter's — both
//! contracts seed an `Array([Cell(u64(0))])`.

use async_trait::async_trait;

use midnight_base_crypto::fab::AlignedValue;
use midnight_onchain_runtime::context::QueryContext;
use midnight_onchain_runtime::cost_model::INITIAL_COST_MODEL;
use midnight_onchain_runtime::ops::{Key, Op};
use midnight_onchain_runtime::result_mode::ResultModeGather;
use midnight_onchain_runtime::state::{
    ContractMaintenanceAuthority, ContractOperation, ContractState, EntryPointBuf, StateValue,
};
use midnight_storage::arena::Sp;
use midnight_storage::db::InMemoryDB;
use midnight_storage::storage::{Array, HashMap as StorageHashMap};

use crate::error::{ContractRuntimeError, Result};
use crate::executable::{
    CircuitCallContext, ConstructorContext, ContractExecutable, ExecuteCircuitResult,
    InitializeResult,
};
use crate::types::{CircuitId, VerifierKey};
use crate::utils::zswap_utils::CompactZswapLocalState;

/// Circuit id the registry fixture exports.
const INCREMENT_BY_CIRCUIT: &str = "incrementBy";

/// The registry's provable circuit id as an owned [`CircuitId`].
#[must_use]
pub fn increment_by_circuit_id() -> CircuitId {
    CircuitId::new(INCREMENT_BY_CIRCUIT)
}

/// Concrete Rust [`ContractExecutable`] for the registry fixture.
///
/// Stateful (`PrivateState = u64`) and constructor-arg-less
/// (`ConstructorArgs = ()`). Mirrors [`super::counter::CounterExecutable`]
/// and [`super::mint::MintExecutable`] in shape — a thin wrapper
/// around an optional embedded verifier key.
#[derive(Debug, Clone, Default)]
pub struct RegistryExecutable {
    embedded_vk: Option<VerifierKey>,
}

impl RegistryExecutable {
    #[must_use]
    pub fn new() -> Self {
        Self { embedded_vk: None }
    }

    #[must_use]
    pub fn with_verifier_key(vk: VerifierKey) -> Self {
        Self {
            embedded_vk: Some(vk),
        }
    }
}

/// Typed `incrementBy` arguments — sugar so callers can pass real
/// values rather than raw [`AlignedValue`]s.
#[derive(Debug, Clone, Copy)]
pub struct IncrementByArgs {
    /// `Uint<16>` — the amount to add to the on-chain `round`.
    /// Compact source declared the type as `Uint<16>` (max 65535)
    /// to keep the `addi` immediate within the runtime's `u32` slot.
    pub amount: u16,
}

impl IncrementByArgs {
    /// Encode the single argument as the [`AlignedValue`] vector the
    /// circuit's input encoding expects. Matches `descriptor_1`'s
    /// `toValue` in `contract/index.js` — a `Uint<16>` packed into a
    /// 2-byte alignment.
    #[must_use]
    pub fn to_aligned_values(self) -> Vec<AlignedValue> {
        vec![AlignedValue::from(self.amount)]
    }
}

/// The skeleton initial state — `Array([Null])`. The constructor's
/// three ops (`push u8(0); pushs u64(0); ins n=1`) replace the `Null`
/// with a `Cell(u64(0))`, matching the on-chain `round: Counter`
/// initial value.
fn initial_contract_state_skeleton(embedded_vk: Option<&VerifierKey>) -> ContractState<InMemoryDB> {
    let array = StateValue::Array(Array::from(vec![StateValue::Null]));
    let entry: EntryPointBuf = INCREMENT_BY_CIRCUIT.as_bytes().into();
    let op = match embedded_vk {
        Some(vk) => {
            let parsed: midnight_transient_crypto::proofs::VerifierKey =
                midnight_serialize::tagged_deserialize(&mut vk.as_bytes()).unwrap_or_else(|e| {
                    panic!(
                        "embedded verifier key failed to tagged_deserialize — \
                         fixture is corrupted or compiler version drifted: {e}",
                    )
                });
            ContractOperation::new(Some(parsed))
        }
        None => ContractOperation::new(None),
    };
    ContractState::<InMemoryDB>::new(
        array,
        StorageHashMap::new().insert(entry, op),
        ContractMaintenanceAuthority::default(),
    )
}

/// VM op sequence for the constructor. Byte-identical to the
/// counter's — both contracts seed `Array([Cell(u64(0))])` from
/// `Array([Null])`.
fn constructor_ops() -> Vec<Op<ResultModeGather, InMemoryDB>> {
    vec![
        Op::Push {
            storage: false,
            value: StateValue::Cell(Sp::new(AlignedValue::from(0u8))),
        },
        Op::Push {
            storage: true,
            value: StateValue::Cell(Sp::new(AlignedValue::from(0u64))),
        },
        Op::Ins {
            cached: false,
            n: 1,
        },
    ]
}

/// VM op sequence for `incrementBy(amount)`. Mirrors
/// `_incrementBy_0` in `contract/index.js` — three ops:
///
/// - `idx [u8(0)] pushPath` — read + push_path the current value.
/// - `addi <amount>` — increment top of stack by the runtime amount.
///   The `compactc` JS embeds the dynamic argument as the static
///   immediate at circuit-execution time (the verifier sees the
///   transcribed amount, the proof binds it to the input field
///   element).
/// - `ins n=1, cached=true` — write the new value back, reusing the
///   path pushed by `idx`.
fn increment_by_ops(amount: u16) -> Vec<Op<ResultModeGather, InMemoryDB>> {
    let path: Array<Key, InMemoryDB> = Array::from(vec![Key::Value(AlignedValue::from(0u8))]);
    vec![
        Op::Idx {
            cached: false,
            push_path: true,
            path,
        },
        Op::Addi {
            immediate: u32::from(amount),
        },
        Op::Ins { cached: true, n: 1 },
    ]
}

/// Decode the single `Uint<16>` argument from the AlignedValue input
/// vector. Errors loudly when the argument count is off.
fn decode_args(args: &[AlignedValue]) -> Result<u16> {
    if args.len() != 1 {
        return Err(ContractRuntimeError::Provider {
            provider: "RegistryExecutable",
            message: format!(
                "incrementBy takes 1 argument (amount: Uint<16>), got {}",
                args.len()
            ),
        });
    }
    if args[0].value.0.len() != 1 {
        return Err(ContractRuntimeError::Provider {
            provider: "RegistryExecutable",
            message: format!(
                "argument 'amount' must be a single Uint<16> value, got {} atoms",
                args[0].value.0.len()
            ),
        });
    }
    u16::try_from(&args[0].value.0[0]).map_err(|e| ContractRuntimeError::Provider {
        provider: "RegistryExecutable",
        message: format!("argument 'amount' is not a Uint<16>: {e:?}"),
    })
}

/// Run a gather-mode query against a [`QueryContext`]. Same shape as
/// the counter executable's `run_gather` helper.
fn run_gather(
    context: &QueryContext<InMemoryDB>,
    ops: &[Op<ResultModeGather, InMemoryDB>],
) -> Result<midnight_onchain_runtime::context::QueryResults<ResultModeGather, InMemoryDB>> {
    context
        .query::<ResultModeGather>(ops, None, &INITIAL_COST_MODEL)
        .map_err(|e| ContractRuntimeError::CircuitExecution(format!("{e:?}")))
}

/// The witness function `localCount`'s rotation rule baked into the
/// executable. The TS reference reads `[nextPrivateState, result]`
/// from the user-supplied witness function; the moonproof analogue
/// is to bake one canonical rule in here.
///
/// Rule: `(observed, next_private_state) = (current, current + 1)`.
/// Each call observes the wallet-side counter and increments it.
/// Saturating add so the test fixture can't overflow even under
/// pathological repeats.
fn local_count_witness(current: u64) -> (u64, u64) {
    (current, current.saturating_add(1))
}

#[async_trait]
impl ContractExecutable for RegistryExecutable {
    type PrivateState = u64;
    type ConstructorArgs = ();

    fn provable_circuit_ids(&self) -> Vec<CircuitId> {
        vec![increment_by_circuit_id()]
    }

    fn embedded_verifier_key(&self, circuit_id: &CircuitId) -> Option<VerifierKey> {
        if circuit_id.as_str() == INCREMENT_BY_CIRCUIT {
            self.embedded_vk.clone()
        } else {
            None
        }
    }

    async fn initialize(
        &self,
        ctx: ConstructorContext<Self::PrivateState>,
        _args: Self::ConstructorArgs,
    ) -> Result<InitializeResult<Self::PrivateState>> {
        let skeleton = initial_contract_state_skeleton(self.embedded_vk.as_ref());
        let dummy_address = midnight_coin_structure::contract::ContractAddress(
            midnight_base_crypto::hash::HashOutput([0u8; 32]),
        );
        let query_ctx = QueryContext::new(skeleton.data.clone(), dummy_address);
        let result = run_gather(&query_ctx, &constructor_ops())?;
        let mut post_state = skeleton;
        post_state.data = result.context.state.clone();
        Ok(InitializeResult {
            initial_contract_state: post_state,
            // Initial private state — caller's seed value. The
            // contract's deploy flow plumbs `ctx.initial_private_state`
            // through unchanged: callers that want a non-zero seed
            // pass it via `DeployContractOptions::initial_private_state`.
            initial_private_state: ctx.initial_private_state,
            initial_zswap_local_state: CompactZswapLocalState::empty(ctx.coin_public_key),
        })
    }

    async fn execute_circuit(
        &self,
        circuit_id: &CircuitId,
        ctx: CircuitCallContext<Self::PrivateState>,
        args: Vec<AlignedValue>,
    ) -> Result<ExecuteCircuitResult<Self::PrivateState, serde_json::Value>> {
        if circuit_id.as_str() != INCREMENT_BY_CIRCUIT {
            return Err(ContractRuntimeError::Provider {
                provider: "RegistryExecutable",
                message: format!(
                    "unknown circuit '{}' — registry exports only 'incrementBy'",
                    circuit_id.as_str()
                ),
            });
        }

        let amount = decode_args(&args)?;

        // Witness call: read the current private state, rotate per
        // the witness rule. The result is the value the circuit
        // returns; the next-private-state goes into the result for
        // the caller's serializer to persist.
        let (observed, next_private_state) = local_count_witness(ctx.private_state);

        // Run the public op sequence — increment the on-chain counter
        // by `amount`.
        let ops = increment_by_ops(amount);
        let query_ctx = QueryContext::new(ctx.contract_state.data.clone(), ctx.contract_address);
        let result = run_gather(&query_ctx, &ops)?;

        let mut post_state = ctx.contract_state.clone();
        post_state.data = result.context.state.clone();

        // Encode I/O for the prototype. Input = the single Uint<16>
        // argument, output = the witness's u64 return value (matches
        // `descriptor_0.toValue(result_0)` in the JS).
        let input =
            AlignedValue::concat(args.iter().collect::<Vec<&AlignedValue>>().iter().copied());
        let output = AlignedValue::from(observed);

        // The witness's return value also lands in
        // `partialProofData.privateTranscriptOutputs` — exactly one
        // entry per `_localCount_0` call.
        let private_transcript_outputs = vec![AlignedValue::from(observed)];

        Ok(ExecuteCircuitResult {
            next_contract_state: post_state,
            next_private_state,
            next_zswap_local_state: CompactZswapLocalState::empty(ctx.coin_public_key),
            input,
            output,
            // Surface the observed witness value as the typed JS-level
            // return — JSON number for the u64.
            result: serde_json::Value::Number(observed.into()),
            public_transcript: ops,
            private_transcript_outputs,
            // No `Op::Popeq` in the public transcript → no read
            // results to gather. (The `Popeq` ops only appear in the
            // `ledger()` accessor, which the runtime doesn't run as
            // part of the call-tx pipeline.)
            popeq_read_results: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::CoinPublicKey;
    use midnight_base_crypto::signatures::SigningKey;
    use midnight_base_crypto::time::Timestamp;
    use midnight_coin_structure::contract::ContractAddress;
    use midnight_ledger::structure::INITIAL_PARAMETERS;

    fn dummy_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[0x42u8; 32]).expect("32 bytes parse")
    }

    fn dummy_ctor_context(seed: u64) -> ConstructorContext<u64> {
        ConstructorContext {
            initial_private_state: seed,
            initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
            coin_public_key: CoinPublicKey([0u8; 32]),
            signing_key: dummy_signing_key(),
        }
    }

    fn dummy_call_context(
        contract_state: ContractState<InMemoryDB>,
        private_state: u64,
    ) -> CircuitCallContext<u64> {
        CircuitCallContext {
            contract_address: ContractAddress(midnight_base_crypto::hash::HashOutput([0x77u8; 32])),
            contract_state,
            private_state,
            ledger_parameters: INITIAL_PARAMETERS.clone(),
            coin_public_key: CoinPublicKey([0xAA; 32]),
            tblock: Timestamp::from_secs(0),
        }
    }

    #[test]
    fn provable_circuit_ids_lists_increment_by_only() {
        let r = RegistryExecutable::new();
        let ids = r.provable_circuit_ids();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].as_str(), "incrementBy");
    }

    #[test]
    fn embedded_verifier_key_returns_none_for_unknown_circuit() {
        let r = RegistryExecutable::with_verifier_key(VerifierKey::new(vec![0u8; 32]));
        assert!(r.embedded_verifier_key(&CircuitId::new("other")).is_none());
    }

    #[tokio::test]
    async fn initialize_threads_caller_seed_through_to_initial_private_state() {
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(42), ()).await.unwrap();
        assert_eq!(
            init.initial_private_state, 42,
            "caller-supplied seed must reach `initial_private_state` unchanged",
        );
    }

    #[tokio::test]
    async fn initialize_produces_well_formed_state() {
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(0), ()).await.unwrap();
        let mut bytes = Vec::new();
        midnight_serialize::tagged_serialize(&init.initial_contract_state, &mut bytes)
            .expect("initial state must tagged_serialize");
        assert!(!bytes.is_empty());
    }

    #[tokio::test]
    async fn initialize_registers_increment_by_operation() {
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(0), ()).await.unwrap();
        let entry: EntryPointBuf = INCREMENT_BY_CIRCUIT.as_bytes().into();
        assert!(init.initial_contract_state.operations.get(&entry).is_some());
    }

    #[tokio::test]
    async fn execute_increment_by_rejects_unknown_circuit_id() {
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(0), ()).await.unwrap();
        let err = r
            .execute_circuit(
                &CircuitId::new("unknown"),
                dummy_call_context(init.initial_contract_state, 0),
                IncrementByArgs { amount: 1 }.to_aligned_values(),
            )
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("unknown circuit"));
    }

    #[tokio::test]
    async fn execute_increment_by_rejects_wrong_arg_count() {
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(0), ()).await.unwrap();
        let err = r
            .execute_circuit(
                &increment_by_circuit_id(),
                dummy_call_context(init.initial_contract_state, 0),
                vec![],
            )
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("1 argument"));
    }

    #[tokio::test]
    async fn execute_increment_by_advances_on_chain_state() {
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(0), ()).await.unwrap();
        let result = r
            .execute_circuit(
                &increment_by_circuit_id(),
                dummy_call_context(init.initial_contract_state.clone(), 0),
                IncrementByArgs { amount: 5 }.to_aligned_values(),
            )
            .await
            .unwrap();
        let mut init_bytes = Vec::new();
        let mut post_bytes = Vec::new();
        midnight_serialize::tagged_serialize(&init.initial_contract_state, &mut init_bytes)
            .unwrap();
        midnight_serialize::tagged_serialize(&result.next_contract_state, &mut post_bytes).unwrap();
        assert_ne!(
            init_bytes, post_bytes,
            "incrementBy must advance the on-chain state"
        );
    }

    #[tokio::test]
    async fn execute_increment_by_rotates_private_state() {
        // The witness rule is `(observed, next) = (current, current + 1)`.
        // Verify it: given current = 7, next must be 8.
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(0), ()).await.unwrap();
        let result = r
            .execute_circuit(
                &increment_by_circuit_id(),
                dummy_call_context(init.initial_contract_state, 7),
                IncrementByArgs { amount: 1 }.to_aligned_values(),
            )
            .await
            .unwrap();
        assert_eq!(result.next_private_state, 8);
        // The output AlignedValue carries the observed (pre-rotation)
        // value — round-trip it back.
        let recovered = u64::try_from(&result.output.value.0[0]).unwrap();
        assert_eq!(recovered, 7);
    }

    #[tokio::test]
    async fn execute_increment_by_emits_one_private_transcript_output() {
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(0), ()).await.unwrap();
        let result = r
            .execute_circuit(
                &increment_by_circuit_id(),
                dummy_call_context(init.initial_contract_state, 99),
                IncrementByArgs { amount: 1 }.to_aligned_values(),
            )
            .await
            .unwrap();
        assert_eq!(
            result.private_transcript_outputs.len(),
            1,
            "_localCount_0 emits exactly one private transcript output"
        );
        let observed = u64::try_from(&result.private_transcript_outputs[0].value.0[0]).unwrap();
        assert_eq!(observed, 99);
    }

    #[tokio::test]
    async fn execute_increment_by_returns_witness_value_as_circuit_result() {
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(0), ()).await.unwrap();
        let result = r
            .execute_circuit(
                &increment_by_circuit_id(),
                dummy_call_context(init.initial_contract_state, 123),
                IncrementByArgs { amount: 1 }.to_aligned_values(),
            )
            .await
            .unwrap();
        // `result` is a serde_json::Value::Number — round-trip via
        // u64.
        let n = result.result.as_u64().expect("result is u64-shaped");
        assert_eq!(n, 123);
    }

    #[test]
    fn increment_by_args_to_aligned_values_emits_one_value() {
        let args = IncrementByArgs { amount: 256 };
        let avs = args.to_aligned_values();
        assert_eq!(avs.len(), 1);
        let recovered = u16::try_from(&avs[0].value.0[0]).unwrap();
        assert_eq!(recovered, 256);
    }

    #[test]
    fn local_count_witness_rotates_by_one() {
        let (observed, next) = local_count_witness(0);
        assert_eq!(observed, 0);
        assert_eq!(next, 1);
        let (observed, next) = local_count_witness(u64::MAX);
        assert_eq!(observed, u64::MAX);
        assert_eq!(next, u64::MAX, "saturating_add caps at u64::MAX");
    }

    #[tokio::test]
    async fn two_successive_calls_advance_private_state_by_two() {
        // Drive the witness rotation across two calls. The caller is
        // responsible for threading `next_private_state` from call N
        // into `private_state` of call N+1 (the runtime's
        // `submit_call_tx::SubmitCallTxOptions::initial_private_state`
        // does exactly this when configured with a serializer). Here
        // we simulate the threading inline.
        let r = RegistryExecutable::new();
        let init = r.initialize(dummy_ctor_context(0), ()).await.unwrap();

        let r1 = r
            .execute_circuit(
                &increment_by_circuit_id(),
                dummy_call_context(init.initial_contract_state.clone(), 0),
                IncrementByArgs { amount: 1 }.to_aligned_values(),
            )
            .await
            .unwrap();
        assert_eq!(r1.next_private_state, 1);

        let r2 = r
            .execute_circuit(
                &increment_by_circuit_id(),
                dummy_call_context(r1.next_contract_state, r1.next_private_state),
                IncrementByArgs { amount: 1 }.to_aligned_values(),
            )
            .await
            .unwrap();
        assert_eq!(r2.next_private_state, 2);
        // The second call's `result` (witness-observed value) is 1 —
        // proves the private state actually rotated, not just looked
        // like it did.
        assert_eq!(r2.result.as_u64(), Some(1));
    }
}
