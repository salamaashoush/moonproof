//! [`CounterExecutable`] — Rust-native `ContractExecutable` impl for
//! the counter fixture under `crates/test-fixtures/contracts/counter/`.
//!
//! This is the first concrete contract for the runtime — it exists to
//! prove that the deploy + call pipeline composes end-to-end against a
//! real compiled Compact contract. The VM op sequences below are
//! byte-for-byte equivalents of what `contract/index.js` generates;
//! the reference JS is committed alongside the fixture so drift is
//! caught on compiler bumps.
//!
//! # Contract layout
//!
//! ```compact
//! export ledger round: Counter;
//! export circuit increment(): [] { round.increment(1); }
//! ```
//!
//! Ledger state is an `Array` with one element — a `Cell<u64>` holding
//! the counter value. The constructor installs a zero cell; the
//! `increment` circuit reads the current value, adds 1, and writes it
//! back.
//!
//! # VM op sequences
//!
//! Copied from the `compactc`-generated `contract/index.js`:
//!
//! **Constructor** (`initialState` in JS):
//! ```text
//! push u8(0)          — array index for the `ins`
//! pushs u64(0)        — storage cell: initial counter value
//! ins n=1             — insert cell at path [u8(0)]
//! ```
//!
//! **`increment`** circuit:
//! ```text
//! idxp path=[u8(0)]   — read + push_path the current value at index 0
//! addi 1              — increment top of stack by 1
//! insc n=1            — insert new value back (cached=true — reuses
//!                       the pushed path)
//! ```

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

/// Circuit id the counter fixture exports. Private to the crate so
/// typed wrappers can cross-reference it without stringly-typing the
/// value.
const INCREMENT_CIRCUIT: &str = "increment";

/// The counter's provable circuit id as an owned [`CircuitId`] —
/// handy shorthand for callers of
/// [`CircuitCallTx::call`](crate::tx_interfaces::CircuitCallTx::call).
#[must_use]
pub fn increment_circuit_id() -> CircuitId {
    CircuitId::new(INCREMENT_CIRCUIT)
}

/// Concrete Rust [`ContractExecutable`] for the counter fixture.
///
/// Optionally carries the verifier key for `increment`, so callers
/// that have the key in hand can let [`ContractExecutable::embedded_verifier_key`]
/// short-circuit the filesystem lookup. Construct via
/// [`CounterExecutable::new`] (no embedded key) or
/// [`CounterExecutable::with_verifier_key`].
#[derive(Debug, Clone, Default)]
pub struct CounterExecutable {
    embedded_vk: Option<VerifierKey>,
}

impl CounterExecutable {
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

/// The initial [`ContractState`] the counter's constructor runs
/// against — an `Array` with one `Null` element. The constructor's
/// `ins` op replaces that `Null` with a `Cell(0u64)`.
///
/// Matching the JS constructor pattern at
/// `contract/index.js::initialState()`.
fn initial_contract_state_skeleton(embedded_vk: Option<&VerifierKey>) -> ContractState<InMemoryDB> {
    let array = StateValue::Array(Array::from(vec![StateValue::Null]));
    let entry: EntryPointBuf = INCREMENT_CIRCUIT.as_bytes().into();
    // Translate `embedded_vk` (opaque bytes) into the ledger's
    // typed `midnight_transient_crypto::proofs::VerifierKey`. The
    // ledger accepts an `Option<VerifierKey>` — `None` means "circuit
    // declared but no key installed yet", which is the TS default for
    // a fresh constructor state.
    // The `.verifier` bytes compactc emits are tagged-serialized —
    // use `tagged_deserialize`, matching the ledger's own
    // `test_utilities::verifier_key` helper. Silent deserialization
    // failure would defeat the whole point of embedding the key, so
    // we panic on parse failure — the fixture's bytes are controlled
    // by our build tree and a parse error means the fixture is
    // corrupted or the compiler version shifted.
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

/// The VM op sequence for the counter's constructor. Drop-in Rust
/// rewrite of the JS-generated `initialState()` ops.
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

/// The VM op sequence for `increment`. Drop-in Rust rewrite of the
/// JS-generated `_increment_0` ops.
fn increment_ops() -> Vec<Op<ResultModeGather, InMemoryDB>> {
    let path: Array<Key, InMemoryDB> = Array::from(vec![Key::Value(AlignedValue::from(0u8))]);
    vec![
        Op::Idx {
            cached: false,
            push_path: true,
            path,
        },
        Op::Addi { immediate: 1 },
        Op::Ins { cached: true, n: 1 },
    ]
}

/// Run a gather-mode query against a [`QueryContext`]. Surfaces the
/// transcript rejection as a [`ContractRuntimeError::CircuitExecution`]
/// so callers don't need to reach into the VM error type.
fn run_gather(
    context: &QueryContext<InMemoryDB>,
    ops: &[Op<ResultModeGather, InMemoryDB>],
) -> Result<midnight_onchain_runtime::context::QueryResults<ResultModeGather, InMemoryDB>> {
    context
        .query::<ResultModeGather>(ops, None, &INITIAL_COST_MODEL)
        .map_err(|e| ContractRuntimeError::CircuitExecution(format!("{e:?}")))
}

#[async_trait]
impl ContractExecutable for CounterExecutable {
    type PrivateState = ();
    type ConstructorArgs = ();

    fn provable_circuit_ids(&self) -> Vec<CircuitId> {
        vec![increment_circuit_id()]
    }

    fn embedded_verifier_key(&self, circuit_id: &CircuitId) -> Option<VerifierKey> {
        if circuit_id.as_str() == INCREMENT_CIRCUIT {
            self.embedded_vk.clone()
        } else {
            None
        }
    }

    async fn initialize(
        &self,
        _ctx: ConstructorContext<Self::PrivateState>,
        _args: Self::ConstructorArgs,
    ) -> Result<InitializeResult<Self::PrivateState>> {
        // Start state: Array([Null]). Run constructor ops. Pull out
        // the resulting ContractState.
        let skeleton = initial_contract_state_skeleton(self.embedded_vk.as_ref());
        // The constructor runs under a dummy contract address — the
        // real address is derived by `ContractDeploy::new` later,
        // deterministically from the resulting contract state + a
        // fresh nonce. Using the all-zeros address here is canonical
        // for pre-deploy execution (matches the JS
        // `dummyContractAddress()` the runtime uses internally).
        let dummy_address = midnight_coin_structure::contract::ContractAddress(
            midnight_base_crypto::hash::HashOutput([0u8; 32]),
        );
        let query_ctx = QueryContext::new(skeleton.data.clone(), dummy_address);
        let result = run_gather(&query_ctx, &constructor_ops())?;
        // Replace the state's data with the post-execution state.
        let mut post_state = skeleton;
        post_state.data = result.context.state.clone();
        Ok(InitializeResult {
            initial_contract_state: post_state,
            initial_private_state: (),
            initial_zswap_local_state: CompactZswapLocalState::empty(_ctx.coin_public_key),
        })
    }

    async fn execute_circuit(
        &self,
        circuit_id: &CircuitId,
        ctx: CircuitCallContext<Self::PrivateState>,
        args: Vec<AlignedValue>,
    ) -> Result<ExecuteCircuitResult<Self::PrivateState, serde_json::Value>> {
        if circuit_id.as_str() != INCREMENT_CIRCUIT {
            return Err(ContractRuntimeError::Provider {
                provider: "CounterExecutable",
                message: format!(
                    "unknown circuit '{}' — counter exports only 'increment'",
                    circuit_id.as_str()
                ),
            });
        }
        if !args.is_empty() {
            return Err(ContractRuntimeError::Provider {
                provider: "CounterExecutable",
                message: format!("increment takes no arguments, got {}", args.len()),
            });
        }

        let query_ctx = QueryContext::new(ctx.contract_state.data.clone(), ctx.contract_address);
        let result = run_gather(&query_ctx, &increment_ops())?;

        let mut post_state = ctx.contract_state.clone();
        post_state.data = result.context.state.clone();

        Ok(ExecuteCircuitResult {
            next_contract_state: post_state,
            next_private_state: (),
            next_zswap_local_state: CompactZswapLocalState::empty(ctx.coin_public_key),
            input: AlignedValue::from(()),
            output: AlignedValue::from(()),
            result: serde_json::Value::Null,
            public_transcript: extract_public_transcript(&result),
            private_transcript_outputs: Vec::new(),
            // Counter's `increment` doesn't emit `Op::Popeq` — no
            // read results to gather.
            popeq_read_results: Vec::new(),
        })
    }
}

/// Extract the gather-mode transcript ops we just executed. For the
/// counter's `increment` circuit the ops are statically known (see
/// [`increment_ops`]) and contain no `Op::Popeq` reads, so we return
/// them verbatim. Downstream
/// [`crate::utils::ledger_utils::build_contract_call_prototype`]
/// partitions this into guaranteed + fallible halves via
/// `partition_transcripts`; without this the ZKIR rejects the proof
/// with a "public transcript input mismatch" error because the
/// circuit expected the increment ops and received an empty program.
fn extract_public_transcript(
    _results: &midnight_onchain_runtime::context::QueryResults<ResultModeGather, InMemoryDB>,
) -> Vec<Op<ResultModeGather, InMemoryDB>> {
    increment_ops()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::CoinPublicKey;
    use midnight_base_crypto::signatures::SigningKey;
    use midnight_base_crypto::time::Timestamp;
    use midnight_ledger::structure::INITIAL_PARAMETERS;

    fn dummy_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[0x11u8; 32]).expect("32 bytes parse")
    }

    fn dummy_ctor_context() -> ConstructorContext<()> {
        ConstructorContext {
            initial_private_state: (),
            initial_zswap_local_state: CompactZswapLocalState::empty(CoinPublicKey([0u8; 32])),
            coin_public_key: CoinPublicKey([0u8; 32]),
            signing_key: dummy_signing_key(),
        }
    }

    fn dummy_call_context(contract_state: ContractState<InMemoryDB>) -> CircuitCallContext<()> {
        CircuitCallContext {
            contract_address: midnight_coin_structure::contract::ContractAddress(
                midnight_base_crypto::hash::HashOutput([0x55u8; 32]),
            ),
            contract_state,
            private_state: (),
            ledger_parameters: INITIAL_PARAMETERS.clone(),
            coin_public_key: CoinPublicKey([0u8; 32]),
            tblock: Timestamp::from_secs(0),
        }
    }

    #[test]
    fn provable_circuit_ids_lists_increment_only() {
        let c = CounterExecutable::new();
        let ids = c.provable_circuit_ids();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].as_str(), "increment");
    }

    #[test]
    fn embedded_verifier_key_roundtrips_when_constructed_with_vk() {
        let vk_bytes = vec![0xaa; 1351];
        let c = CounterExecutable::with_verifier_key(VerifierKey::new(vk_bytes.clone()));
        let got = c.embedded_verifier_key(&increment_circuit_id()).unwrap();
        assert_eq!(got.as_bytes(), &vk_bytes);
    }

    #[test]
    fn embedded_verifier_key_returns_none_for_unknown_circuit() {
        let c = CounterExecutable::with_verifier_key(VerifierKey::new(vec![0u8; 1351]));
        assert!(c.embedded_verifier_key(&CircuitId::new("other")).is_none());
    }

    #[tokio::test]
    async fn initialize_produces_well_formed_contract_state() {
        let c = CounterExecutable::new();
        let result = c.initialize(dummy_ctor_context(), ()).await.unwrap();
        // Round-trip the resulting state through tagged_serialize —
        // if the VM left it in an inconsistent shape this would error.
        let mut bytes = Vec::new();
        midnight_serialize::tagged_serialize(&result.initial_contract_state, &mut bytes)
            .expect("initial contract state must be tagged-serializable");
        assert!(!bytes.is_empty());
    }

    #[tokio::test]
    async fn initialize_produces_different_state_than_empty_array_skeleton() {
        // The constructor's `ins` op replaces the initial Array(Null)
        // with Array(Cell(u64(0))) — so the post-constructor state
        // must differ from the pre-constructor skeleton.
        let c = CounterExecutable::new();
        let result = c.initialize(dummy_ctor_context(), ()).await.unwrap();

        let skeleton = initial_contract_state_skeleton(None);
        let mut init_bytes = Vec::new();
        let mut skel_bytes = Vec::new();
        midnight_serialize::tagged_serialize(&result.initial_contract_state, &mut init_bytes)
            .unwrap();
        midnight_serialize::tagged_serialize(&skeleton, &mut skel_bytes).unwrap();
        assert_ne!(
            init_bytes, skel_bytes,
            "constructor ops must transform the skeleton state",
        );
    }

    #[tokio::test]
    async fn initialize_preserves_increment_operation_in_operations_map() {
        let c = CounterExecutable::new();
        let result = c.initialize(dummy_ctor_context(), ()).await.unwrap();
        let entry: EntryPointBuf = INCREMENT_CIRCUIT.as_bytes().into();
        assert!(result
            .initial_contract_state
            .operations
            .get(&entry)
            .is_some());
    }

    #[tokio::test]
    async fn execute_increment_rejects_unknown_circuit_id() {
        let c = CounterExecutable::new();
        let init = c.initialize(dummy_ctor_context(), ()).await.unwrap();
        let err = c
            .execute_circuit(
                &CircuitId::new("unknown"),
                dummy_call_context(init.initial_contract_state),
                vec![],
            )
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("unknown circuit"));
    }

    #[tokio::test]
    async fn execute_increment_rejects_non_empty_args() {
        let c = CounterExecutable::new();
        let init = c.initialize(dummy_ctor_context(), ()).await.unwrap();
        let err = c
            .execute_circuit(
                &increment_circuit_id(),
                dummy_call_context(init.initial_contract_state),
                vec![AlignedValue::from(0u8)],
            )
            .await
            .unwrap_err();
        assert!(format!("{err}").contains("no arguments"));
    }

    #[tokio::test]
    async fn execute_increment_advances_counter_state() {
        let c = CounterExecutable::new();
        let init = c.initialize(dummy_ctor_context(), ()).await.unwrap();

        // Run increment once.
        let after_one = c
            .execute_circuit(
                &increment_circuit_id(),
                dummy_call_context(init.initial_contract_state.clone()),
                vec![],
            )
            .await
            .unwrap();

        // Run increment again from the post-first state.
        let after_two = c
            .execute_circuit(
                &increment_circuit_id(),
                dummy_call_context(after_one.next_contract_state.clone()),
                vec![],
            )
            .await
            .unwrap();

        // The two post-execution states must differ — if the VM
        // genuinely ran the op sequence, the counter value is now
        // distinct. Serialised round-trip inequality is a robust way
        // to assert this without pinning to the exact u64 byte
        // layout.
        let mut after_one_bytes = Vec::new();
        let mut after_two_bytes = Vec::new();
        midnight_serialize::tagged_serialize(&after_one.next_contract_state, &mut after_one_bytes)
            .unwrap();
        midnight_serialize::tagged_serialize(&after_two.next_contract_state, &mut after_two_bytes)
            .unwrap();
        assert_ne!(
            after_one_bytes, after_two_bytes,
            "increment must change the on-chain state between successive runs"
        );

        // And the post-init → post-first-increment delta is also
        // non-empty.
        let mut init_bytes = Vec::new();
        midnight_serialize::tagged_serialize(&init.initial_contract_state, &mut init_bytes)
            .unwrap();
        assert_ne!(init_bytes, after_one_bytes);
    }
}
