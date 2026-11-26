//! Bindings for [`moonproof_runtime::ContractRuntimeState`] — the
//! indexer-driven contract state holder. Tracks the latest observed
//! `ContractState` plus monotonic `(tx_id, block_height)` markers so
//! callers can fold further `contractAction` ticks safely.

use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::serialize::tagged_deserialize;
use moonproof_runtime::ContractRuntimeState as RtState;
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::napi::contract_state::ContractStateHandle;

#[napi]
pub struct ContractRuntimeState {
    inner: RtState,
}

#[napi]
impl ContractRuntimeState {
    /// Construct from a contract address (32 raw bytes OR
    /// tagged-serialized) and an initial [`ContractStateHandle`].
    #[napi(constructor)]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        address_bytes: Uint8Array,
        initial_state: &ContractStateHandle,
    ) -> Result<Self> {
        let address = de_address(&address_bytes)?;
        let state = (*initial_state.inner).clone();
        Ok(Self {
            inner: RtState::new(address, state),
        })
    }

    /// Lower-case 64-char hex of the contract address — matches the
    /// indexer's wire convention.
    #[napi]
    pub fn address_hex(&self) -> String {
        self.inner.address_hex()
    }

    /// Tagged-serialized contract address bytes.
    #[napi]
    pub fn address_bytes(&self) -> Uint8Array {
        Uint8Array::from(self.inner.address().0.0.to_vec())
    }

    /// Current (latest-observed) `ContractState` as a [`ContractStateHandle`].
    #[napi]
    pub fn current_state(&self) -> ContractStateHandle {
        ContractStateHandle::from_rust(self.inner.current_state().clone())
    }

    /// Tx id of the most recently folded `contractAction` tick, if any.
    #[napi]
    pub fn last_observed_tx_id(&self) -> Option<i64> {
        self.inner.last_observed_tx_id()
    }

    /// Block height of the most recently folded tick, if any.
    #[napi]
    pub fn last_observed_block_height(&self) -> Option<i64> {
        self.inner.last_observed_block_height()
    }

    /// Fold a newly-observed `contractAction` tick — updates the
    /// state and the `(tx_id, block_height)` markers if the new
    /// values are monotonically newer.
    #[napi]
    pub fn apply_observed(
        &mut self,
        new_state: &ContractStateHandle,
        tx_id: i64,
        block_height: i64,
    ) {
        let cs = (*new_state.inner).clone();
        self.inner.apply_observed(cs, tx_id, block_height);
    }
}

// =====================================================================
// Helpers
// =====================================================================

fn de_address(bytes: &[u8]) -> Result<ContractAddress> {
    if bytes.len() == 32 {
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        return Ok(ContractAddress(HashOutput(arr)));
    }
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("ContractAddress deserialize: {e}")))
}
