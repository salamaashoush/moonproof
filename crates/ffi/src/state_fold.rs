//! Per-contract client-side state — [`ContractRuntimeState`] +
//! [`fold_contract_actions`].
//!
//! Mirrors `moonproof_runtime::state`. The runtime state holds the
//! address + the latest observed [`ContractState<InMemoryDB>`] +
//! tick-watermark fields. Hosts use it to track a deployed contract's
//! current state without re-querying the indexer for every read.
//!
//! Storage-bound midnight types (`ContractState<InMemoryDB>`) ride
//! the wire as tagged-serialize bytes per the established orphan-rule
//! pattern.

use std::sync::Arc;

use moonproof_contracts::fold_contract_actions as rust_fold;
use moonproof_indexer_client::ContractActionTickRaw as RustTick;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_runtime::state::{
    contract_address_to_hex as rust_contract_address_to_hex,
    ContractRuntimeState as RustContractRuntimeState,
};

use crate::indexer_subscriptions::ContractActionTickRaw;
use crate::providers::{ContractAddressBytes, ContractStateBytes, RuntimeError};

// =============================================================================
// ContractRuntimeState — opaque Object wrapping the runtime crate's struct.
// =============================================================================

/// Per-contract client-side runtime state. Construct via
/// [`Self::new`] (right after a local deploy, before any indexer
/// round-trip) or [`Self::from_observed`] (from the first
/// `contractAction` tick the indexer returns). Advance with
/// [`fold_contract_actions`].
#[derive(uniffi::Object)]
pub struct ContractRuntimeState {
    pub(crate) inner: std::sync::Mutex<RustContractRuntimeState>,
}

#[uniffi::export]
impl ContractRuntimeState {
    /// Construct from an address + an initial `ContractState`
    /// (tagged-serialized bytes). Used immediately after a deploy
    /// when the host already knows the address it asked the ledger
    /// to install at.
    #[uniffi::constructor]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        address: ContractAddressBytes,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        initial_state: ContractStateBytes,
    ) -> Result<Arc<Self>, RuntimeError> {
        let addr = address.into_rust().map_err(RuntimeError::from)?;
        let state = initial_state.into_rust().map_err(RuntimeError::from)?;
        Ok(Arc::new(Self {
            inner: std::sync::Mutex::new(RustContractRuntimeState::new(addr, state)),
        }))
    }

    /// Construct by parsing a `ContractActionTickRaw` — typically the
    /// first tick returned by the indexer's `contractAction` query.
    /// The expected address must match what the tick reports.
    #[uniffi::constructor]
    pub fn from_observed(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        expected_address: ContractAddressBytes,
        tick: ContractActionTickRaw,
    ) -> Result<Arc<Self>, RuntimeError> {
        let expected = expected_address.into_rust().map_err(RuntimeError::from)?;
        let rust_tick = ffi_tick_to_rust(tick);
        let inner = moonproof_contracts::state_fold::from_observed(expected, &rust_tick)
            .map_err(RuntimeError::from)?;
        Ok(Arc::new(Self {
            inner: std::sync::Mutex::new(inner),
        }))
    }

    /// Lower-case 64-char hex of the contract address.
    pub fn address_hex(&self) -> String {
        self.lock().address_hex()
    }

    /// Tagged-serialized contract address bytes (raw `Vec<u8>` form,
    /// mirroring the napi surface).
    pub fn address_bytes(&self) -> Result<Vec<u8>, RuntimeError> {
        Ok(self.address()?.bytes)
    }

    /// Tagged-serialize the contract address.
    pub fn address(&self) -> Result<ContractAddressBytes, RuntimeError> {
        let mut buf = Vec::with_capacity(64);
        tagged_serialize(self.lock().address(), &mut buf).map_err(|e| RuntimeError::Runtime {
            details: format!("ContractRuntimeState.address: serialize: {e}"),
        })?;
        Ok(ContractAddressBytes { bytes: buf })
    }

    /// The latest observed `ContractState` as a
    /// [`crate::contract_state::ContractStateHandle`] — schema-aware
    /// `read_*_field` access without re-deserializing. Mirrors the
    /// napi surface.
    pub fn current_state(&self) -> Arc<crate::contract_state::ContractStateHandle> {
        Arc::new(crate::contract_state::ContractStateHandle::from_rust(
            self.lock().current_state().clone(),
        ))
    }

    /// The latest observed `ContractState`, tagged-serialized.
    pub fn current_state_bytes(&self) -> Result<ContractStateBytes, RuntimeError> {
        let mut buf = Vec::with_capacity(256);
        tagged_serialize(self.lock().current_state(), &mut buf).map_err(|e| {
            RuntimeError::Runtime {
                details: format!("ContractRuntimeState.current_state_bytes: serialize: {e}"),
            }
        })?;
        Ok(ContractStateBytes { bytes: buf })
    }

    /// Transaction id of the most recent tick we folded in, or `None`
    /// if no tick has been folded yet.
    pub fn last_observed_tx_id(&self) -> Option<i64> {
        self.lock().last_observed_tx_id()
    }

    /// Block height of the most recent tick we folded in.
    pub fn last_observed_block_height(&self) -> Option<i64> {
        self.lock().last_observed_block_height()
    }

    /// Fold a newly-observed `contractAction` tick — updates the state
    /// and the `(tx_id, block_height)` markers if they are
    /// monotonically newer. Mirrors the napi surface; the functional
    /// alternative is [`fold_contract_actions`].
    pub fn apply_observed(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        new_state: Arc<crate::contract_state::ContractStateHandle>,
        tx_id: i64,
        block_height: i64,
    ) {
        let cs = (*new_state.inner).clone();
        self.lock().apply_observed(cs, tx_id, block_height);
    }
}

impl ContractRuntimeState {
    fn lock(&self) -> std::sync::MutexGuard<'_, RustContractRuntimeState> {
        self.inner.lock().expect("ContractRuntimeState mutex")
    }
}

// =============================================================================
// fold_contract_actions — replay a batch of ticks into a runtime state.
// =============================================================================

fn ffi_tick_to_rust(tick: ContractActionTickRaw) -> RustTick {
    use moonproof_indexer_client::{
        BlockRef as RustBlockRef, ContractActionKind as RustKind,
        ContractBalance as RustContractBalance,
    };
    let kind = match tick.kind {
        crate::indexer::ContractActionKind::Deploy => RustKind::Deploy,
        crate::indexer::ContractActionKind::Call => RustKind::Call,
        crate::indexer::ContractActionKind::Update => RustKind::Update,
    };
    RustTick {
        kind,
        address: tick.address,
        state: tick.state,
        zswap_state: tick.zswap_state,
        unshielded_balances: tick
            .unshielded_balances
            .into_iter()
            .map(|b| RustContractBalance {
                token_type: b.token_type,
                amount: b.amount,
            })
            .collect(),
        entry_point: tick.entry_point,
        transaction_id: tick.transaction_id,
        transaction_hash: tick.transaction_hash,
        block: RustBlockRef {
            hash: tick.block.hash,
            height: tick.block.height,
        },
    }
}

/// Replay a batch of `ContractActionTickRaw` ticks into the given
/// runtime state, returning a new state. Ticks whose `address`
/// doesn't match the state's address are skipped — the indexer's
/// address-filtered subscriptions normally won't include them, but
/// the guard is preserved for defense-in-depth.
#[uniffi::export]
pub fn fold_contract_actions(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<ContractRuntimeState>,
    ticks: Vec<ContractActionTickRaw>,
) -> Result<Arc<ContractRuntimeState>, RuntimeError> {
    let rust_ticks: Vec<RustTick> = ticks.into_iter().map(ffi_tick_to_rust).collect();
    let next = rust_fold(state.lock().clone(), rust_ticks).map_err(RuntimeError::from)?;
    Ok(Arc::new(ContractRuntimeState {
        inner: std::sync::Mutex::new(next),
    }))
}

// =============================================================================
// Hex codec helpers — mirror moonproof_runtime::state's free fns.
// =============================================================================

/// Decode a hex-encoded tagged `ContractState` blob (as the indexer's
/// `contractAction.state` carries) into [`ContractStateBytes`].
#[uniffi::export]
pub fn decode_contract_state_hex(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    hex_str: String,
) -> Result<ContractStateBytes, RuntimeError> {
    use moonproof_ledger::onchain_runtime::state::ContractState;
    use moonproof_ledger::storage::db::InMemoryDB;
    let bytes = hex::decode(&hex_str).map_err(|e| RuntimeError::Runtime {
        details: format!("decode_contract_state_hex: hex: {e}"),
    })?;
    // Validate the bytes parse as a ContractState before returning,
    // so callers get a clean error here rather than later in the
    // pipeline.
    let _: ContractState<InMemoryDB> =
        tagged_deserialize(&mut bytes.as_slice()).map_err(|e| RuntimeError::Runtime {
            details: format!("decode_contract_state_hex: deserialize: {e}"),
        })?;
    Ok(ContractStateBytes { bytes })
}

/// Hex-encode the tagged `ContractState` bytes carried by a
/// [`ContractStateBytes`]. Inverse of [`decode_contract_state_hex`].
#[uniffi::export]
pub fn encode_contract_state_hex(state: ContractStateBytes) -> String {
    hex::encode(state.bytes)
}

/// Lower-case 64-char hex of a tagged `ContractAddress`. Mirrors the
/// free helper in [`crate::maintenance::contract_address_to_hex`]
/// but lives here too since the runtime crate exports it as
/// `state::contract_address_to_hex`.
#[uniffi::export]
pub fn address_to_hex(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    address: ContractAddressBytes,
) -> Result<String, RuntimeError> {
    let addr = address.into_rust().map_err(RuntimeError::from)?;
    Ok(rust_contract_address_to_hex(&addr))
}
