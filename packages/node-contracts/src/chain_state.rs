//! Chain-state query helpers — thin wrappers over the host crate's
//! [`moonproof_contracts::query_full`], [`moonproof_contracts::query_public`],
//! and [`moonproof_contracts::query_with_private_state`].
//!
//! `query_full` is the canonical "fetch the contract state once, decode
//! many fields off it" entry point. The returned bytes are tagged-
//! serialized `ContractState` — wrap with
//! `ContractStateHandle.fromBytes(bytes)` (from `@moonproof/runtime`)
//! to read individual ledger fields synchronously.

use std::sync::Arc;

use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_contracts::{
    query_public as rt_query_public, query_with_private_state as rt_query_with_private_state,
    ContractRuntimeError,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::callbacks::{PrivateStateProvider, PublicDataProvider};

fn de_address(
    bytes: &[u8],
) -> Result<moonproof_ledger::coin_structure::contract::ContractAddress> {
    tagged_deserialize(&mut std::io::Cursor::new(bytes))
        .map_err(|e| Error::from_reason(format!("ContractAddress deserialize: {e}")))
}

fn ser_state(
    state: &moonproof_ledger::onchain_runtime::state::ContractState<moonproof_ledger::storage::db::InMemoryDB>,
) -> Result<Buffer> {
    let mut out = Vec::with_capacity(256);
    tagged_serialize(state, &mut out)
        .map_err(|e| Error::from_reason(format!("ContractState serialize: {e}")))?;
    Ok(Buffer::from(out))
}

/// Public + private-data half of [`PublicContractStates`].
#[napi(object)]
pub struct PublicContractStates {
    pub zswap_chain_state_bytes: Buffer,
    pub contract_state_bytes: Buffer,
    pub ledger_parameters_bytes: Buffer,
}

/// Public + private states bundle returned by
/// [`query_with_private_state`].
#[napi(object)]
pub struct ContractStates {
    pub zswap_chain_state_bytes: Buffer,
    pub contract_state_bytes: Buffer,
    pub ledger_parameters_bytes: Buffer,
    /// Opaque private-state bytes pulled from the private-state
    /// provider. Caller-supplied serializer round-trips this on its
    /// own boundary.
    pub private_state_bytes: Buffer,
}

/// Fetch the contract's current on-chain `ContractState` in one async
/// round-trip. Returns tagged-serialized bytes — wrap with
/// `ContractStateHandle.fromBytes(bytes)` (`@moonproof/runtime`) to
/// read individual ledger fields synchronously.
///
/// Mirrors the host crate's [`moonproof_contracts::query_full`]; that fn
/// takes a [`HasPublicData`](moonproof_contracts::providers::HasPublicData)
/// capability bundle but the napi seam holds a raw
/// [`PublicDataProvider`], so we call through to
/// `query_contract_state` and apply the same `NotFound` mapping.
#[napi]
pub async fn query_full(
    public_data: &PublicDataProvider,
    address_bytes: Buffer,
) -> Result<Buffer> {
    let inner: Arc<dyn moonproof_contracts::providers::PublicDataProvider> =
        public_data.inner.clone();
    let address = de_address(&address_bytes)?;
    let state = inner
        .query_contract_state(&address, None)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?
        .ok_or_else(|| {
            Error::from_reason(
                ContractRuntimeError::NotFound(format!(
                    "no contract deployed at {}",
                    moonproof_runtime::contract_address_to_hex(&address),
                ))
                .to_string(),
            )
        })?;
    ser_state(&state)
}

/// Fetch the public states (zswap chain state + contract state +
/// ledger parameters) at `address`. Each field rides as tagged-
/// serialized bytes.
#[napi]
pub async fn query_public(
    public_data: &PublicDataProvider,
    address_bytes: Buffer,
) -> Result<PublicContractStates> {
    let inner: Arc<dyn moonproof_contracts::providers::PublicDataProvider> =
        public_data.inner.clone();
    let address = de_address(&address_bytes)?;
    let bundle = rt_query_public(&inner, &address)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(PublicContractStates {
        zswap_chain_state_bytes: Buffer::from(bundle.zswap_chain_state_bytes),
        contract_state_bytes: ser_state(&bundle.contract_state)?,
        ledger_parameters_bytes: Buffer::from(bundle.ledger_parameters_bytes),
    })
}

/// Fetch public states + the private state stored under
/// `private_state_id`. The private-state bytes are returned exactly
/// as the [`PrivateStateProvider`] stored them.
#[napi]
pub async fn query_with_private_state(
    public_data: &PublicDataProvider,
    private_state: &PrivateStateProvider,
    address_bytes: Buffer,
    private_state_id: String,
) -> Result<ContractStates> {
    let pd: Arc<dyn moonproof_contracts::providers::PublicDataProvider> =
        public_data.inner.clone();
    let ps: Arc<dyn moonproof_contracts::providers::PrivateStateProvider> =
        private_state.inner.clone();
    let address = de_address(&address_bytes)?;
    let psi = moonproof_contracts::types::PrivateStateId::new(private_state_id);
    let bundle = rt_query_with_private_state(&pd, &ps, &address, &psi)
        .await
        .map_err(|e| Error::from_reason(e.to_string()))?;
    Ok(ContractStates {
        zswap_chain_state_bytes: Buffer::from(bundle.zswap_chain_state_bytes),
        contract_state_bytes: ser_state(&bundle.contract_state)?,
        ledger_parameters_bytes: Buffer::from(bundle.ledger_parameters_bytes),
        private_state_bytes: Buffer::from(bundle.private_state),
    })
}
