//! Chain-state query helpers — thin wrappers over the host crate's
//! [`moonproof_contracts::query_full`], [`moonproof_contracts::query_public`],
//! and [`moonproof_contracts::query_with_private_state`]. Mirrors
//! `packages/node-contracts/src/chain_state.rs`.
//!
//! `query_full` is the canonical "fetch the contract state once, decode
//! many fields off it" entry point. The returned bytes are tagged-
//! serialized `ContractState` — wrap with
//! `ContractStateHandle::from_bytes(bytes)` (`moonproof-ffi`)
//! to read individual ledger fields synchronously.

use std::sync::Arc;

use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_contracts::{
    query_public as rt_query_public, query_with_private_state as rt_query_with_private_state,
    ContractRuntimeError,
};

use crate::providers::{ContractAddressBytes, ContractProviders, RuntimeError};

#[derive(Clone, uniffi::Record)]
pub struct PublicContractStates {
    pub zswap_chain_state_bytes: Vec<u8>,
    pub contract_state_bytes: Vec<u8>,
    pub ledger_parameters_bytes: Vec<u8>,
}

#[derive(Clone, uniffi::Record)]
pub struct ContractStates {
    pub zswap_chain_state_bytes: Vec<u8>,
    pub contract_state_bytes: Vec<u8>,
    pub ledger_parameters_bytes: Vec<u8>,
    /// Opaque private-state bytes pulled from the private-state
    /// provider. Caller-supplied serializer round-trips this on its
    /// own boundary.
    pub private_state_bytes: Vec<u8>,
}

fn de_address(
    bytes: &[u8],
) -> Result<moonproof_ledger::coin_structure::contract::ContractAddress, RuntimeError> {
    if bytes.len() == 32 {
        let mut arr = [0u8; 32];
        arr.copy_from_slice(bytes);
        return Ok(moonproof_ledger::coin_structure::contract::ContractAddress(
            moonproof_ledger::base_crypto::hash::HashOutput(arr),
        ));
    }
    tagged_deserialize(&mut std::io::Cursor::new(bytes)).map_err(|e| RuntimeError::Runtime {
        details: format!("ContractAddress deserialize: {e}"),
    })
}

fn ser_state(
    state: &moonproof_ledger::onchain_runtime::state::ContractState<moonproof_ledger::storage::db::InMemoryDB>,
) -> Result<Vec<u8>, RuntimeError> {
    let mut out = Vec::with_capacity(256);
    tagged_serialize(state, &mut out).map_err(|e| RuntimeError::Runtime {
        details: format!("ContractState serialize: {e}"),
    })?;
    Ok(out)
}

/// Fetch the contract's current on-chain `ContractState` in one async
/// round-trip. Returns tagged-serialized bytes.
#[uniffi::export(async_runtime = "tokio")]
pub async fn query_full(
    providers: Arc<ContractProviders>,
    address: ContractAddressBytes,
) -> Result<Vec<u8>, RuntimeError> {
    let pd: Arc<dyn moonproof_contracts::providers::PublicDataProvider> =
        providers.inner.public_data.clone();
    let address = de_address(&address.bytes)?;
    let state = pd
        .query_contract_state(&address, None)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: e.to_string(),
        })?
        .ok_or_else(|| {
            RuntimeError::Runtime {
                details: ContractRuntimeError::NotFound(format!(
                    "no contract deployed at {}",
                    moonproof_runtime::contract_address_to_hex(&address),
                ))
                .to_string(),
            }
        })?;
    ser_state(&state)
}

/// Fetch the public states (zswap chain state + contract state +
/// ledger parameters) at `address`.
#[uniffi::export(async_runtime = "tokio")]
pub async fn query_public(
    providers: Arc<ContractProviders>,
    address: ContractAddressBytes,
) -> Result<PublicContractStates, RuntimeError> {
    let pd: Arc<dyn moonproof_contracts::providers::PublicDataProvider> =
        providers.inner.public_data.clone();
    let address = de_address(&address.bytes)?;
    let bundle = rt_query_public(&pd, &address)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: e.to_string(),
        })?;
    Ok(PublicContractStates {
        zswap_chain_state_bytes: bundle.zswap_chain_state_bytes,
        contract_state_bytes: ser_state(&bundle.contract_state)?,
        ledger_parameters_bytes: bundle.ledger_parameters_bytes,
    })
}

/// Fetch public states + the private state stored under
/// `private_state_id`.
#[uniffi::export(async_runtime = "tokio")]
pub async fn query_with_private_state(
    providers: Arc<ContractProviders>,
    address: ContractAddressBytes,
    private_state_id: String,
) -> Result<ContractStates, RuntimeError> {
    let pd: Arc<dyn moonproof_contracts::providers::PublicDataProvider> =
        providers.inner.public_data.clone();
    let ps: Arc<dyn moonproof_contracts::providers::PrivateStateProvider> =
        providers.inner.private_state.clone();
    let address = de_address(&address.bytes)?;
    let psi = moonproof_contracts::types::PrivateStateId::new(private_state_id);
    let bundle = rt_query_with_private_state(&pd, &ps, &address, &psi)
        .await
        .map_err(|e| RuntimeError::Runtime {
            details: e.to_string(),
        })?;
    Ok(ContractStates {
        zswap_chain_state_bytes: bundle.zswap_chain_state_bytes,
        contract_state_bytes: ser_state(&bundle.contract_state)?,
        ledger_parameters_bytes: bundle.ledger_parameters_bytes,
        private_state_bytes: bundle.private_state,
    })
}
