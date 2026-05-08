//! Bindings for [`moonproof_runtime::ContractRuntimeState`] — the
//! indexer-driven contract state holder. Tracks the latest observed
//! `ContractState` plus monotonic `(tx_id, block_height)` markers so
//! callers can fold further `contractAction` ticks safely.
//!
//! Indexer-driven advance helpers (`fold_contract_actions` over a
//! `ContractActionTickRaw`) live SDK-side in `crates/ffi-uniffi` —
//! that crate owns the indexer-client wire types. Here we expose the
//! raw `apply_observed` advance method so any host that's already
//! parsed the indexer wire payload can drive forward.

use std::sync::Arc;
use std::sync::Mutex;

use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::contract::ContractAddress;
use midnight_serialize::tagged_deserialize;
use moonproof_runtime::ContractRuntimeState as RtState;

use crate::contract_state::ContractStateHandle;
use crate::error::RuntimeFfiError;

#[derive(uniffi::Object)]
pub struct ContractRuntimeState {
    inner: Mutex<RtState>,
}

#[uniffi::export]
impl ContractRuntimeState {
    /// Construct from a contract address (32 raw bytes OR
    /// tagged-serialized) and an initial [`ContractStateHandle`].
    #[uniffi::constructor]
    pub fn new(
        address_bytes: Vec<u8>,
        initial_state: Arc<ContractStateHandle>,
    ) -> Result<Arc<Self>, RuntimeFfiError> {
        let address = de_address(&address_bytes)?;
        let state = (*initial_state.inner).clone();
        Ok(Arc::new(Self {
            inner: Mutex::new(RtState::new(address, state)),
        }))
    }

    /// Lower-case 64-char hex of the contract address.
    pub fn address_hex(&self) -> String {
        self.inner.lock().expect("ContractRuntimeState mutex").address_hex()
    }

    /// Tagged-serialized contract address bytes (the raw 32-byte form).
    pub fn address_bytes(&self) -> Vec<u8> {
        let g = self.inner.lock().expect("ContractRuntimeState mutex");
        g.address().0 .0.to_vec()
    }

    /// Current (latest-observed) `ContractState` as a
    /// [`ContractStateHandle`].
    pub fn current_state(&self) -> Arc<ContractStateHandle> {
        let g = self.inner.lock().expect("ContractRuntimeState mutex");
        Arc::new(ContractStateHandle::from_rust(g.current_state().clone()))
    }

    /// Tx id of the most recently folded `contractAction` tick.
    pub fn last_observed_tx_id(&self) -> Option<i64> {
        self.inner.lock().expect("ContractRuntimeState mutex").last_observed_tx_id()
    }

    /// Block height of the most recently folded tick.
    pub fn last_observed_block_height(&self) -> Option<i64> {
        self.inner
            .lock()
            .expect("ContractRuntimeState mutex")
            .last_observed_block_height()
    }

    /// Fold a newly-observed `contractAction` tick — updates the state
    /// and the `(tx_id, block_height)` markers if they are
    /// monotonically newer.
    pub fn apply_observed(
        &self,
        new_state: Arc<ContractStateHandle>,
        tx_id: i64,
        block_height: i64,
    ) {
        let cs = (*new_state.inner).clone();
        self.inner
            .lock()
            .expect("ContractRuntimeState mutex")
            .apply_observed(cs, tx_id, block_height);
    }
}

// =====================================================================
// Helpers
// =====================================================================

fn de_address(bytes: &[u8]) -> Result<ContractAddress, RuntimeFfiError> {
    if bytes.len() == 32 {
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        return Ok(ContractAddress(HashOutput(arr)));
    }
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| RuntimeFfiError::runtime(format!("ContractAddress deserialize: {e}")))
}
