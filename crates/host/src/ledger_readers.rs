//! Async ledger-field readers — fetch the contract state via a
//! [`PublicDataProvider`] and delegate atom decoding to the sync
//! helpers in [`moonproof_runtime::ledger`].

use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::StateValue;
use midnight_storage::db::InMemoryDB;
use moonproof_runtime::ledger::{
    self, AtomBuffer, HistoricMerkleTreeSnapshot, MerkleTreeSnapshot,
};

use crate::error::{ContractRuntimeError, Result};
use crate::providers::{HasPublicData, PublicDataProvider};

/// Fetch the contract's ChargedState via the indexer + return the
/// inline `StateValue` cell at `index`.
async fn fetch_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<StateValue<InMemoryDB>> {
    let state = providers
        .public_data()
        .query_contract_state(address, None)
        .await?
        .ok_or_else(|| {
            ContractRuntimeError::NotFound(format!(
                "no contract deployed at {}",
                moonproof_runtime::contract_address_to_hex(address),
            ))
        })?;
    ledger::field_at(&state, index).map_err(Into::into)
}

pub async fn read_counter_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<AtomBuffer> {
    let cell = fetch_field(providers, address, index).await?;
    ledger::counter_atoms(&cell).map_err(Into::into)
}

pub async fn read_cell_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<AtomBuffer> {
    let cell = fetch_field(providers, address, index).await?;
    ledger::cell_atoms(&cell).map_err(Into::into)
}

pub async fn read_map_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<Vec<(AtomBuffer, AtomBuffer)>> {
    let cell = fetch_field(providers, address, index).await?;
    ledger::map_entries(&cell).map_err(Into::into)
}

pub async fn read_set_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<Vec<AtomBuffer>> {
    let cell = fetch_field(providers, address, index).await?;
    ledger::set_entries(&cell).map_err(Into::into)
}

pub async fn read_list_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<Vec<AtomBuffer>> {
    let cell = fetch_field(providers, address, index).await?;
    ledger::list_entries(&cell).map_err(Into::into)
}

pub async fn read_merkle_tree_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<MerkleTreeSnapshot> {
    let cell = fetch_field(providers, address, index).await?;
    ledger::merkle_tree_snapshot(&cell).map_err(Into::into)
}

pub async fn read_historic_merkle_tree_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<HistoricMerkleTreeSnapshot> {
    let cell = fetch_field(providers, address, index).await?;
    ledger::historic_merkle_tree_snapshot(&cell).map_err(Into::into)
}
