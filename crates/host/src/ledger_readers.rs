//! Async ledger-field readers — fetch one `StateValue` slot from the
//! contract's root array via a [`PublicDataProvider`] and surface it
//! as raw atom buffers ([`AtomBuffer`]) for downstream typed
//! decoders.
//!
//! Lives in the host crate because each reader takes a provider
//! that's network-bound (calls into the indexer). The pure-compute
//! `AtomBuffer` / `MerkleTreeSnapshot` types live in
//! [`moonproof_runtime::ledger`].

use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::StateValue;
use moonproof_runtime::ledger::{
    merkle_root_bytes, AtomBuffer, HistoricMerkleTreeSnapshot, MerkleTreeSnapshot,
};
use crate::error::{ContractRuntimeError, Result};

use crate::providers::{HasPublicData, PublicDataProvider};

/// Internal: pull the contract's root `StateValue::Array` and return
/// the cell at `index`. Shared by every reader below.
async fn fetch_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<StateValue<midnight_storage::db::InMemoryDB>> {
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
    let inner = match state.data.get_ref() {
        StateValue::Array(arr) => {
            let len = arr.len();
            arr.get(index).map(|sp| (*sp).clone()).ok_or_else(|| {
                ContractRuntimeError::Provider {
                    provider: "runtime::ledger",
                    message: format!(
                        "ledger field index {index} out of range (state has {len} elements)"
                    ),
                }
            })?
        }
        other => {
            return Err(ContractRuntimeError::Provider {
                provider: "runtime::ledger",
                message: format!("expected ledger root to be StateValue::Array, got {other:?}"),
            });
        }
    };
    Ok(inner)
}

/// Read a `Counter`-storage ledger field.
pub async fn read_counter_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<AtomBuffer> {
    let cell = fetch_field(providers, address, index).await?;
    match &cell {
        StateValue::Cell(sp) => Ok(AtomBuffer::from_aligned(&**sp)),
        other => Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Counter cell at index {index}, got {other:?}"),
        }),
    }
}

/// Read a `Cell<T>`-storage ledger field.
pub async fn read_cell_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<AtomBuffer> {
    let cell = fetch_field(providers, address, index).await?;
    match &cell {
        StateValue::Cell(sp) => Ok(AtomBuffer::from_aligned(&**sp)),
        other => Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Cell at index {index}, got {other:?}"),
        }),
    }
}

/// Read a `Map<K, V>`-storage ledger field.
pub async fn read_map_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<Vec<(AtomBuffer, AtomBuffer)>> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::Map(map) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Map at index {index}, got {cell:?}"),
        });
    };
    let mut out = Vec::with_capacity(map.size());
    for entry in map.iter() {
        let (k_sp, v_sp) = &*entry;
        out.push((AtomBuffer::from_aligned(&**k_sp), AtomBuffer::from_inline(&*v_sp)?));
    }
    Ok(out)
}

/// Read a `Set<T>`-storage ledger field.
pub async fn read_set_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<Vec<AtomBuffer>> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::Map(map) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected Set at index {index}, got {cell:?}"),
        });
    };
    let mut out = Vec::with_capacity(map.size());
    for entry in map.iter() {
        let (k_sp, _) = &*entry;
        out.push(AtomBuffer::from_aligned(&**k_sp));
    }
    Ok(out)
}

/// Read a `List<T>`-storage ledger field.
pub async fn read_list_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<Vec<AtomBuffer>> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::Array(arr) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected List at index {index}, got {cell:?}"),
        });
    };
    let mut out = Vec::with_capacity(arr.len() as usize);
    for item in arr.iter() {
        out.push(AtomBuffer::from_inline(&*item)?);
    }
    Ok(out)
}

/// Read a `MerkleTree<depth, T>`-storage ledger field.
pub async fn read_merkle_tree_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<MerkleTreeSnapshot> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::BoundedMerkleTree(tree) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected MerkleTree at index {index}, got {cell:?}"),
        });
    };
    Ok(MerkleTreeSnapshot {
        root: merkle_root_bytes(tree),
        height: tree.height(),
    })
}

/// Read a `HistoricMerkleTree<depth, T>`-storage ledger field.
pub async fn read_historic_merkle_tree_atoms<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<HistoricMerkleTreeSnapshot> {
    let cell = fetch_field(providers, address, index).await?;
    match &cell {
        StateValue::BoundedMerkleTree(mt) => Ok(HistoricMerkleTreeSnapshot {
            live: MerkleTreeSnapshot {
                root: merkle_root_bytes(mt),
                height: mt.height(),
            },
            history: Vec::new(),
        }),
        StateValue::Array(arr) => {
            let live_sp = arr.get(0).ok_or_else(|| ContractRuntimeError::Provider {
                provider: "runtime::ledger",
                message: "HistoricMerkleTree array empty".to_owned(),
            })?;
            let live = match &*live_sp {
                StateValue::BoundedMerkleTree(mt) => MerkleTreeSnapshot {
                    root: merkle_root_bytes(mt),
                    height: mt.height(),
                },
                other => {
                    return Err(ContractRuntimeError::Provider {
                        provider: "runtime::ledger",
                        message: format!(
                            "HistoricMerkleTree slot 0 was not a MerkleTree: {other:?}"
                        ),
                    });
                }
            };
            let mut history = Vec::new();
            for i in 1..arr.len() {
                if let Some(slot) = arr.get(i) {
                    if let StateValue::BoundedMerkleTree(mt) = &*slot {
                        history.push(MerkleTreeSnapshot {
                            root: merkle_root_bytes(mt),
                            height: mt.height(),
                        });
                    }
                }
            }
            Ok(HistoricMerkleTreeSnapshot { live, history })
        }
        other => Err(ContractRuntimeError::Provider {
            provider: "runtime::ledger",
            message: format!("expected HistoricMerkleTree at index {index}, got {other:?}"),
        }),
    }
}
