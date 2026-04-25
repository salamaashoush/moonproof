//! [`ContractExecutable`] — Rust equivalent of TS `CompiledContract`
//! plus the `@midnight-ntwrk/compact-runtime` circuit-execution layer.
//!
//! # What this replaces
//!
//! The TS SDK takes a compiled Compact contract (`.js` output from
//! `compactc`) and uses `@midnight-ntwrk/compact-runtime` to execute
//! its circuits off-chain. That execution produces the
//! `PartialProofData` — public transcript ops, private transcript
//! outputs, input/output field elements — that the ledger's
//! `ContractCallPrototype` then consumes to assemble an unproven
//! contract-call intent.
//!
//! Moonproof's Rust surface replaces the JS `@midnight-ntwrk/compact-
//! runtime` with a thin Rust trait: each contract implementor writes
//! one `impl ContractExecutable` that knows how to run its constructor
//! and each of its provable circuits using `midnight-onchain-runtime`
//! primitives (the `QueryContext` API). The runtime's deploy / call
//! builders then call that impl.
//!
//! # Why a trait rather than a codegen
//!
//! The TS side codegens `.js` from `.compact`. We could mirror that
//! with Rust codegen, but the underlying VM (`midnight-onchain-runtime`)
//! is already in Rust, so a hand-written impl per contract is both
//! simpler and easier to audit. Codegen can land later as an
//! optimisation; the trait contract stays the same.
//!
//! # Generic parameters
//!
//! - `PS` — the contract's private state type. `()` for stateless
//!   contracts.
//! - `R` — a circuit's typed return value (different circuits in the
//!   same contract may have different `R`s; the trait is therefore
//!   parameterised on `R` only at the individual-circuit-method layer,
//!   not the whole-contract layer).
//!
//! # Relationship to `midnight-onchain-runtime`
//!
//! Each `execute_*` method builds the op sequence it wants to emit and
//! runs it via `QueryContext::query` (the Rust equivalent of TS
//! `queryLedgerState`). The returned [`ExecuteCircuitResult`] bundles
//! everything the deploy / call builders need.

use std::fmt::Debug;

use midnight_base_crypto::fab::AlignedValue;
use midnight_base_crypto::signatures::SigningKey;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger::structure::LedgerParameters;
use midnight_onchain_runtime::ops::Op;
use midnight_onchain_runtime::result_mode::ResultModeGather;
use midnight_onchain_runtime::state::ContractState;
use midnight_storage::db::InMemoryDB;

use crate::error::Result;
use crate::types::{CircuitId, CoinPublicKey, VerifierKey};
use crate::utils::zswap_utils::CompactZswapLocalState;

/// The result of running a circuit off-chain (constructor or provable
/// circuit) — everything needed to assemble a `ContractDeploy` /
/// `ContractCallPrototype` downstream.
///
/// Generic on `PS` (private state) and `R` (circuit's typed return).
/// Callers that work with witness-less contracts can use `PS = ()`.
#[derive(Debug, Clone)]
pub struct ExecuteCircuitResult<PS, R> {
    /// The contract state after circuit execution.
    pub next_contract_state: ContractState<InMemoryDB>,
    /// The private state after circuit execution.
    pub next_private_state: PS,
    /// The compact-runtime zswap local state after circuit execution
    /// — every coin the circuit emitted as an `output` (and every
    /// input it consumed). Translated into a ledger-typed
    /// `Offer<ProofPreimage>` by
    /// [`crate::utils::zswap_utils::zswap_state_to_offer`] when the
    /// call-tx pipeline wraps the prototype in a `Transaction`.
    pub next_zswap_local_state: CompactZswapLocalState,
    /// Field-element representation of the circuit arguments.
    pub input: AlignedValue,
    /// Field-element representation of the circuit output.
    pub output: AlignedValue,
    /// The typed JS-level circuit return value.
    pub result: R,
    /// The full public transcript emitted by the circuit, in
    /// `ResultModeGather` mode (inline results alongside reads).
    pub public_transcript: Vec<Op<ResultModeGather, InMemoryDB>>,
    /// Private-witness outputs the circuit emitted, in evaluation
    /// order.
    pub private_transcript_outputs: Vec<AlignedValue>,
    /// Read results gathered while executing the circuit's
    /// `Op::Popeq` ops, in the order they fired.
    ///
    /// This is the gather-mode `QueryResults::events` equivalent —
    /// every `Op::Popeq` in `public_transcript` consumes one entry
    /// from this `Vec` when the gather→verify translation runs.
    /// Empty for circuits that don't read storage (e.g. counter's
    /// `increment`).
    ///
    /// Pattern reference: `program_with_results` in
    /// `midnight-ledger/ledger/tests/fallible.rs`.
    pub popeq_read_results: Vec<AlignedValue>,
}

/// The result of running a contract's constructor.
#[derive(Debug, Clone)]
pub struct InitializeResult<PS> {
    /// The initial contract state the deploy will install.
    pub initial_contract_state: ContractState<InMemoryDB>,
    /// The initial private state (matching the constructor's private
    /// side effects).
    pub initial_private_state: PS,
    /// The initial zswap local state — any coins the constructor
    /// produced.
    pub initial_zswap_local_state: CompactZswapLocalState,
}

/// Call-site context provided to [`ContractExecutable::execute_circuit`].
/// Mirrors the TS `CircuitContext` shape — just the inputs the Rust-
/// side VM needs to set up a `QueryContext`.
#[derive(Debug, Clone)]
pub struct CircuitCallContext<PS> {
    /// The address of the contract whose circuit is being executed.
    pub contract_address: ContractAddress,
    /// The current (pre-execution) contract state.
    pub contract_state: ContractState<InMemoryDB>,
    /// The current private state. The circuit may read and mutate
    /// this; the result is returned in
    /// [`ExecuteCircuitResult::next_private_state`].
    pub private_state: PS,
    /// Ledger parameters in effect at call time. The VM reads block
    /// time etc. from these.
    pub ledger_parameters: LedgerParameters,
    /// The caller's coin public key. Used when the circuit emits
    /// outputs addressed back to the caller.
    pub coin_public_key: CoinPublicKey,
    /// Block time to stamp on the call context. Defaults to
    /// `Timestamp::from_secs(0)` if the caller has no better value.
    pub tblock: Timestamp,
}

/// Constructor context — the subset of [`CircuitCallContext`] that's
/// meaningful before the contract has been deployed (no address yet,
/// no on-chain ledger parameters to read).
#[derive(Debug, Clone)]
pub struct ConstructorContext<PS> {
    /// The initial private state to run the constructor against.
    pub initial_private_state: PS,
    /// The constructor's initial zswap local state — typically empty.
    pub initial_zswap_local_state: CompactZswapLocalState,
    /// The caller's coin public key.
    pub coin_public_key: CoinPublicKey,
    /// The signing key being registered as the contract's maintenance
    /// authority. The constructor embeds this into the initial
    /// contract state.
    pub signing_key: SigningKey,
}

/// Rust equivalent of TS `CompiledContract<C, PS>` + the
/// `@midnight-ntwrk/compact-runtime` wrapper.
///
/// Each contract hand-implements this trait. Tests in
/// [`crate::executable::counter_test_fixture`] (when landed) provide a
/// reference implementation for the counter contract.
///
/// The trait is object-safe when `PS: 'static` and `CtorArgs: 'static`;
/// concrete implementations can be type-erased behind `Arc<dyn
/// ContractExecutable<...>>` when needed.
#[async_trait::async_trait]
pub trait ContractExecutable: Debug + Send + Sync {
    /// The contract's private-state type. `()` for contracts without
    /// private state.
    type PrivateState: Clone + Send + Sync + Debug + 'static;

    /// Typed arguments to the contract's constructor. `()` for
    /// no-arg constructors.
    type ConstructorArgs: Send + Sync + Debug + 'static;

    /// List of circuit ids this contract exposes as provable.
    ///
    /// Matches TS `ContractExecutable.getProvableCircuitIds()`.
    fn provable_circuit_ids(&self) -> Vec<CircuitId>;

    /// The verifier-key for a given circuit, if known. Used by
    /// [`crate::find_deployed_contract`]'s verifier-key check against
    /// the on-chain state.
    ///
    /// Returning `None` means "ask the `ZkConfigProvider`" (the usual
    /// path); returning `Some(vk)` lets implementations embed VKs
    /// inline when that makes sense.
    fn embedded_verifier_key(&self, _circuit_id: &CircuitId) -> Option<VerifierKey> {
        None
    }

    /// Run the contract's constructor. Returns the initial on-chain
    /// state, the initial private state, and the initial zswap local
    /// state.
    ///
    /// Port of TS `contractExec.initialize(initialPrivateState,
    /// ...args)`.
    async fn initialize(
        &self,
        ctx: ConstructorContext<Self::PrivateState>,
        args: Self::ConstructorArgs,
    ) -> Result<InitializeResult<Self::PrivateState>>;

    /// Run a provable circuit.
    ///
    /// Port of TS `contractExec.circuit(circuitId, circuitContext,
    /// ...args)` — returns everything the deploy / call builders need
    /// to assemble a `ContractCallPrototype`.
    ///
    /// `R` is the concrete circuit's return type — kept as
    /// `serde_json::Value` in the trait to keep the trait object-safe;
    /// typed wrappers above the trait downcast to their circuit's
    /// specific return type. Implementations that prefer typed returns
    /// define their own typed convenience methods alongside this one.
    async fn execute_circuit(
        &self,
        circuit_id: &CircuitId,
        ctx: CircuitCallContext<Self::PrivateState>,
        args: Vec<AlignedValue>,
    ) -> Result<ExecuteCircuitResult<Self::PrivateState, serde_json::Value>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    #[derive(Debug)]
    struct StubExecutable;

    #[async_trait]
    impl ContractExecutable for StubExecutable {
        type PrivateState = ();
        type ConstructorArgs = ();

        fn provable_circuit_ids(&self) -> Vec<CircuitId> {
            vec![CircuitId::new("increment")]
        }

        fn embedded_verifier_key(&self, circuit_id: &CircuitId) -> Option<VerifierKey> {
            if circuit_id.as_str() == "increment" {
                Some(VerifierKey::new(vec![0xde, 0xad]))
            } else {
                None
            }
        }

        async fn initialize(
            &self,
            _ctx: ConstructorContext<Self::PrivateState>,
            _args: Self::ConstructorArgs,
        ) -> Result<InitializeResult<Self::PrivateState>> {
            unreachable!("stub")
        }

        async fn execute_circuit(
            &self,
            _circuit_id: &CircuitId,
            _ctx: CircuitCallContext<Self::PrivateState>,
            _args: Vec<AlignedValue>,
        ) -> Result<ExecuteCircuitResult<Self::PrivateState, serde_json::Value>> {
            unreachable!("stub")
        }
    }

    #[test]
    fn provable_circuit_ids_surface_lists_expected_circuits() {
        let e = StubExecutable;
        let ids = e.provable_circuit_ids();
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0].as_str(), "increment");
    }

    #[test]
    fn embedded_verifier_key_returns_some_for_known_circuit() {
        let e = StubExecutable;
        let vk = e
            .embedded_verifier_key(&CircuitId::new("increment"))
            .unwrap();
        assert_eq!(vk.as_bytes(), &[0xde, 0xad]);
    }

    #[test]
    fn embedded_verifier_key_returns_none_for_unknown_circuit() {
        let e = StubExecutable;
        assert!(e
            .embedded_verifier_key(&CircuitId::new("missing"))
            .is_none());
    }
}
