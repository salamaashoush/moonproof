//! Async helper for fetching the full on-chain `ContractState`.
//!
//! The seven per-shape async readers (`read_counter_atoms`,
//! `read_cell_atoms`, `read_map_atoms`, `read_set_atoms`,
//! `read_list_atoms`, `read_merkle_tree_atoms`,
//! `read_historic_merkle_tree_atoms`) used to live here. Each one
//! made a fresh round-trip to the indexer + sliced one field. The
//! runtime crate's sync `walker::*` and `ledger::field_at` already
//! decode any field shape; the only async work was fetching the
//! state. So this module collapses to one helper —
//! [`query_contract_state_full`] — and consumers project as many
//! fields as they need synchronously.
//!
//! ```ignore
//! let state = query_contract_state_full(&providers, &address).await?;
//! let cell = moonproof_runtime::ledger::field_at(&state, 0)?;
//! let buf  = moonproof_runtime::ledger::counter_atoms(&cell)?;
//! ```

use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::ContractState;
use midnight_storage::db::InMemoryDB;

use crate::error::{ContractRuntimeError, Result};
use crate::providers::{HasPublicData, PublicDataProvider};

/// Fetch the contract's current on-chain `ContractState` in one
/// async round-trip. Use the runtime's sync `walker::*` +
/// `ledger::field_at` to project individual fields without further
/// network calls.
///
/// # Errors
///
/// - [`ContractRuntimeError::NotFound`] if no contract is deployed
///   at `address`.
/// - Any error the public-data provider raises.
pub async fn query_contract_state_full<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
) -> Result<ContractState<InMemoryDB>> {
    providers
        .public_data()
        .query_contract_state(address, None)
        .await?
        .ok_or_else(|| {
            ContractRuntimeError::NotFound(format!(
                "no contract deployed at {}",
                moonproof_runtime::contract_address_to_hex(address),
            ))
        })
}
