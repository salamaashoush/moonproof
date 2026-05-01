//! Runtime helpers consumed by the per-contract code that
//! `moonproof-codegen-rust` emits AND by the language-agnostic
//! `moonproof contract read` CLI path.
//!
//! Each `read_<shape>_field` helper covers one `StateValue` variant —
//! Counter / Cell / Map / Set / List / MerkleTree /
//! HistoricMerkleTree — and decodes the on-chain representation
//! against the IR-declared type descriptors into a JSON value the
//! emitted bindings (or a JSON-bound CLI / FFI consumer) can render.

use midnight_base_crypto::fab::AlignedValue;
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::StateValue;
use midnight_storage::db::InMemoryDB;
use moonproof_runtime_ir::ir::{IntLit, TypeDescriptor};
use serde_json::Value as JsonValue;

use crate::error::{ContractRuntimeError, Result};
use crate::providers::{HasPublicData, PublicDataProvider};

/// Internal: pull the contract's root `StateValue::Array` and return
/// the cell at `index`.  Common to every typed reader below.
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
                crate::state::contract_address_to_hex(address),
            ))
        })?;
    let inner = match state.data.get_ref() {
        StateValue::Array(arr) => {
            let len = arr.len();
            arr.get(index).map(|sp| (*sp).clone()).ok_or_else(|| {
                ContractRuntimeError::Provider {
                    provider: "codegen_support",
                    message: format!(
                        "ledger field index {index} out of range (state has {len} elements)"
                    ),
                }
            })?
        }
        other => {
            return Err(ContractRuntimeError::Provider {
                provider: "codegen_support",
                message: format!("expected ledger root to be StateValue::Array, got {other:?}"),
            });
        }
    };
    Ok(inner)
}

fn decode_atom(descriptor: &TypeDescriptor, av: &AlignedValue) -> Result<JsonValue> {
    crate::ir::descriptor::decode_aligned_value_full(descriptor, av).map_err(|e| {
        ContractRuntimeError::Provider {
            provider: "codegen_support",
            message: format!("decoding {:?}: {e}", descriptor),
        }
    })
}

/// Read a `Counter`-storage ledger field at `index` in the contract's
/// root state array.  Counter fields encode a single u64-bounded cell.
pub async fn read_counter_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<u64> {
    let cell = fetch_field(providers, address, index).await?;
    let av = match &cell {
        StateValue::Cell(sp) => (**sp).clone(),
        other => {
            return Err(ContractRuntimeError::Provider {
                provider: "codegen_support",
                message: format!("expected Counter cell at index {index}, got {other:?}"),
            });
        }
    };
    let descriptor = TypeDescriptor::Uint {
        maxval: IntLit::from_u128(u128::from(u64::MAX)),
        alignment_bytes: None,
    };
    let decoded = decode_atom(&descriptor, &av)?;
    if let Some(n) = decoded.as_u64() {
        return Ok(n);
    }
    if let Some(s) = decoded.as_str() {
        if let Ok(n) = s.parse::<u64>() {
            return Ok(n);
        }
    }
    Err(ContractRuntimeError::Provider {
        provider: "codegen_support",
        message: format!("Counter cell decoded to non-u64 JSON: {decoded}"),
    })
}

/// Read a `Cell<T>`-storage ledger field.  Returns the decoded JSON
/// value typed against `descriptor`.
pub async fn read_cell_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
    descriptor: &TypeDescriptor,
) -> Result<JsonValue> {
    let cell = fetch_field(providers, address, index).await?;
    let av = match &cell {
        StateValue::Cell(sp) => (**sp).clone(),
        other => {
            return Err(ContractRuntimeError::Provider {
                provider: "codegen_support",
                message: format!("expected Cell at index {index}, got {other:?}"),
            });
        }
    };
    decode_atom(descriptor, &av)
}

/// Read a `Map<K, V>`-storage ledger field.  Returns a JSON object
/// keyed by the stringified key (since JSON objects are
/// string-keyed).  When `K` doesn't decode to a JSON string (e.g.
/// `Uint<…>` keys), the key's JSON representation is stringified
/// verbatim — `1` → `"1"`, an object → its JSON encoding.
pub async fn read_map_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
    key_descriptor: &TypeDescriptor,
    value_descriptor: &TypeDescriptor,
) -> Result<JsonValue> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::Map(map) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "codegen_support",
            message: format!("expected Map at index {index}, got {cell:?}"),
        });
    };
    let mut out = serde_json::Map::with_capacity(map.size());
    for entry in map.iter() {
        let (k_sp, v_sp) = &*entry;
        let k_json = decode_atom(key_descriptor, &**k_sp)?;
        let v_json = read_inline_value(value_descriptor, &**v_sp)?;
        let key_str = match k_json {
            JsonValue::String(s) => s,
            other => other.to_string(),
        };
        out.insert(key_str, v_json);
    }
    Ok(JsonValue::Object(out))
}

/// Read a `Set<T>`-storage ledger field.  On-chain `Set<T>` is
/// encoded as `Map<T, Null>` so the underlying StateValue is a Map;
/// only the keys are meaningful.
pub async fn read_set_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
    elt_descriptor: &TypeDescriptor,
) -> Result<JsonValue> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::Map(map) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "codegen_support",
            message: format!("expected Set at index {index}, got {cell:?}"),
        });
    };
    let mut out = Vec::with_capacity(map.size());
    for entry in map.iter() {
        let (k_sp, _) = &*entry;
        out.push(decode_atom(elt_descriptor, &**k_sp)?);
    }
    Ok(JsonValue::Array(out))
}

/// Read a `List<T>`-storage ledger field.  On-chain `List<T>` is
/// encoded as a `StateValue::Array` of `Cell<T>` entries (≤ 16).
pub async fn read_list_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
    elt_descriptor: &TypeDescriptor,
) -> Result<JsonValue> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::Array(arr) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "codegen_support",
            message: format!("expected List at index {index}, got {cell:?}"),
        });
    };
    let mut out = Vec::with_capacity(arr.len() as usize);
    for item in arr.iter() {
        out.push(read_inline_value(elt_descriptor, &*item)?);
    }
    Ok(JsonValue::Array(out))
}

/// Read a `MerkleTree<depth, T>`-storage ledger field.  Returns a
/// summary JSON `{ "root": "<hex>", "height": <depth> }` — the full
/// tree is potentially huge and is rarely what the caller needs at
/// the read boundary.
pub async fn read_merkle_tree_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<JsonValue> {
    let cell = fetch_field(providers, address, index).await?;
    let StateValue::BoundedMerkleTree(tree) = &cell else {
        return Err(ContractRuntimeError::Provider {
            provider: "codegen_support",
            message: format!("expected MerkleTree at index {index}, got {cell:?}"),
        });
    };
    Ok(serde_json::json!({
        "root": merkle_root_hex(tree),
        "height": tree.height(),
    }))
}

fn merkle_root_hex<A: midnight_storage::Storable<InMemoryDB>>(
    tree: &midnight_transient_crypto::merkle_tree::MerkleTree<A, InMemoryDB>,
) -> String {
    match tree.root() {
        Some(d) => hex::encode(d.0.as_le_bytes()),
        None => String::new(),
    }
}

/// Read a `HistoricMerkleTree<depth, T>`-storage ledger field.  The
/// runtime represents this as a `StateValue::Array` whose first slot
/// is the live `BoundedMerkleTree` and whose remaining slots track
/// the rolling history window.
pub async fn read_historic_merkle_tree_field<C: HasPublicData + ?Sized>(
    providers: &C,
    address: &ContractAddress,
    index: usize,
) -> Result<JsonValue> {
    let cell = fetch_field(providers, address, index).await?;
    match &cell {
        StateValue::BoundedMerkleTree(mt) => Ok(serde_json::json!({
            "live": { "root": merkle_root_hex(mt), "height": mt.height() },
            "history": [],
        })),
        StateValue::Array(arr) => {
            let live_sp = arr.get(0).ok_or_else(|| ContractRuntimeError::Provider {
                provider: "codegen_support",
                message: "HistoricMerkleTree array empty".to_owned(),
            })?;
            let live_summary = match &*live_sp {
                StateValue::BoundedMerkleTree(mt) => serde_json::json!({
                    "root": merkle_root_hex(mt),
                    "height": mt.height(),
                }),
                other => {
                    return Err(ContractRuntimeError::Provider {
                        provider: "codegen_support",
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
                        history.push(serde_json::json!({
                            "root": merkle_root_hex(mt),
                            "height": mt.height(),
                        }));
                    }
                }
            }
            Ok(serde_json::json!({
                "live": live_summary,
                "history": history,
            }))
        }
        other => Err(ContractRuntimeError::Provider {
            provider: "codegen_support",
            message: format!("expected HistoricMerkleTree at index {index}, got {other:?}"),
        }),
    }
}

/// Decode a `StateValue` whose shape was inlined at a specific slot
/// (e.g. a `Map`'s value or a `List`'s element).  The IR's
/// `TypeDescriptor` for an inlined `Cell<T>` is `T` directly — the
/// runtime wraps it in `Cell` only at storage boundaries.
fn read_inline_value(
    descriptor: &TypeDescriptor,
    sv: &StateValue<InMemoryDB>,
) -> Result<JsonValue> {
    match sv {
        StateValue::Cell(av) => decode_atom(descriptor, &**av),
        StateValue::Null => Ok(JsonValue::Null),
        other => Err(ContractRuntimeError::Provider {
            provider: "codegen_support",
            message: format!(
                "inline StateValue {other:?} has no JSON projection against descriptor {descriptor:?}"
            ),
        }),
    }
}
