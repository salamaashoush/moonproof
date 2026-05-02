//! Circuit-level simulator — layer 2 of moonproof's offline test
//! pyramid.
//!
//! Mirror of TS contract-test pattern (e.g.
//! `example-bboard/contract/src/test/bboard-simulator.ts`'s
//! `BBoardSimulator`):
//!
//! - Wraps a single contract instance's `(contract_state,
//!   private_state, zswap_local_state, contract_address, coin_pk)`
//!   tuple — the ledger calls this a `CircuitContext`.
//! - Executes circuits in place: `circuit.call(args)` runs the
//!   circuit IR, threads the new state back into the wrapper.
//! - No ledger transactions, no proving, no harness.
//!
//! ## Two simulator layers
//!
//! - **Layer 1**: [`crate::Simulator`] — pure ledger replay. Submit
//!   pre-built `Transaction` objects, drains mempool, applies. Used
//!   for tests of the simulator primitive itself or for the deploy +
//!   ledger-state-snapshot half of an e2e dApp test.
//! - **Layer 2**: [`CircuitSimulator`] — pure circuit replay.
//!   Execute named circuits against a contract instance's state.
//!   Used for unit-testing contract logic without ever building a
//!   ledger transaction.
//!
//! The two layers compose: a complete dApp test deploys via layer 1,
//! then drives circuit calls via layer 2 with the deployed
//! `ContractState`.
//!
//! ## Example
//!
//! ```ignore
//! use moonproof_simulator::CircuitSimulator;
//!
//! let mut sim = CircuitSimulator::deploy(executable, Value::Null).await?;
//! sim.call("increment", Value::Null).await?;
//! let next_round = sim.contract_state();   // walk the on-state-value tree
//! ```

use std::sync::Arc;

use midnight_base_crypto::hash::HashOutput;
use midnight_base_crypto::signatures::SigningKey;
use midnight_base_crypto::time::Timestamp;
use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger::structure::INITIAL_PARAMETERS;
use midnight_onchain_runtime::state::ContractState;
use midnight_storage::db::InMemoryDB;
use serde_json::Value;

use moonproof_runtime::executable::{
    CircuitCallContext, ConstructorContext, ExecuteCircuitResult,
};
use moonproof_runtime::types::CoinPublicKey;
use moonproof_runtime::utils::zswap_utils::CompactZswapLocalState;
use moonproof_runtime::{IrExecutable, Witnesses};

use crate::error::{Result, SimulatorError};

/// Layer-2 simulator: drives a single contract's circuits against
/// in-memory state. Offline — no ledger, no proving.
///
/// `Witnesses` impls run synchronously inside circuit execution; pass
/// a real witness adapter or a [`moonproof_runtime::NoWitnesses`]
/// (for witness-free contracts) at construction time via the
/// supplied [`IrExecutable`].
pub struct CircuitSimulator<W: Witnesses + 'static> {
    executable: Arc<IrExecutable<W>>,
    contract_state: ContractState<InMemoryDB>,
    private_state: Value,
    zswap_local_state: CompactZswapLocalState,
    contract_address: ContractAddress,
    coin_public_key: CoinPublicKey,
    block_time: Timestamp,
}

impl<W: Witnesses + 'static> std::fmt::Debug for CircuitSimulator<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CircuitSimulator")
            .field("contract_address", &self.contract_address)
            .field("block_time", &self.block_time)
            .finish_non_exhaustive()
    }
}

impl<W: Witnesses + 'static> CircuitSimulator<W> {
    /// Run the contract's constructor against `ctor_args` and wrap
    /// the resulting state. The contract address is a deterministic
    /// dummy — pass via [`Self::with_address`] if a specific value
    /// matters.
    pub async fn deploy(
        executable: Arc<IrExecutable<W>>,
        ctor_args: Value,
    ) -> Result<Self> {
        let coin_public_key = CoinPublicKey([0u8; 32]);
        let signing_key = SigningKey::from_bytes(&[0x42u8; 32])
            .map_err(|e| SimulatorError::Genesis(format!("signing key: {e:?}")))?;
        let init = executable
            .initialize(
                ConstructorContext {
                    initial_private_state: Value::Null,
                    initial_zswap_local_state: CompactZswapLocalState::empty(coin_public_key),
                    coin_public_key,
                    signing_key,
                },
                ctor_args,
            )
            .await
            .map_err(|e| SimulatorError::Apply(format!("constructor: {e:?}")))?;
        Ok(Self {
            executable,
            contract_state: init.initial_contract_state,
            private_state: init.initial_private_state,
            zswap_local_state: init.initial_zswap_local_state,
            contract_address: ContractAddress(HashOutput([0xa0u8; 32])),
            coin_public_key,
            block_time: Timestamp::from_secs(0),
        })
    }

    /// Wrap a hand-crafted starting state. Use when the test has
    /// already produced a `ContractState` (e.g. from a layer-1
    /// deploy via [`crate::Simulator::apply_unverified_tx`]).
    pub fn from_state(
        executable: Arc<IrExecutable<W>>,
        contract_state: ContractState<InMemoryDB>,
        contract_address: ContractAddress,
        private_state: Value,
        coin_public_key: CoinPublicKey,
    ) -> Self {
        Self {
            executable,
            contract_state,
            private_state,
            zswap_local_state: CompactZswapLocalState::empty(coin_public_key),
            contract_address,
            coin_public_key,
            block_time: Timestamp::from_secs(0),
        }
    }

    /// Set the contract address used in subsequent circuit calls.
    #[must_use]
    pub fn with_address(mut self, address: ContractAddress) -> Self {
        self.contract_address = address;
        self
    }

    /// Set the block timestamp used in subsequent circuit calls.
    /// Affects circuits that read `tblock`.
    #[must_use]
    pub fn with_block_time(mut self, ts: Timestamp) -> Self {
        self.block_time = ts;
        self
    }

    /// Set the caller's coin public key. Affects circuits that emit
    /// shielded outputs to the caller.
    #[must_use]
    pub fn with_coin_public_key(mut self, pk: CoinPublicKey) -> Self {
        self.coin_public_key = pk;
        self
    }

    // --- Read accessors ------------------------------------------------

    #[must_use]
    pub fn contract_state(&self) -> &ContractState<InMemoryDB> {
        &self.contract_state
    }

    #[must_use]
    pub fn private_state(&self) -> &Value {
        &self.private_state
    }

    #[must_use]
    pub fn zswap_local_state(&self) -> &CompactZswapLocalState {
        &self.zswap_local_state
    }

    #[must_use]
    pub fn contract_address(&self) -> &ContractAddress {
        &self.contract_address
    }

    // --- Circuit invocation --------------------------------------------

    /// Execute `circuit_name` with `args`. On success, threads the
    /// new contract / private / zswap-local state into the simulator
    /// and returns the full execution result for assertion
    /// purposes (output value, transcripts, etc.).
    pub async fn call(
        &mut self,
        circuit_name: &str,
        args: Value,
    ) -> Result<ExecuteCircuitResult> {
        let ctx = CircuitCallContext {
            contract_address: self.contract_address,
            contract_state: self.contract_state.clone(),
            private_state: self.private_state.clone(),
            ledger_parameters: INITIAL_PARAMETERS,
            coin_public_key: self.coin_public_key,
            tblock: self.block_time,
        };
        let result = self
            .executable
            .execute_circuit(circuit_name, ctx, args)
            .await
            .map_err(|e| SimulatorError::Apply(format!("circuit {circuit_name}: {e:?}")))?;
        self.contract_state = result.next_contract_state.clone();
        self.private_state = result.next_private_state.clone();
        self.zswap_local_state = result.next_zswap_local_state.clone();
        Ok(result)
    }
}
