//! `ContractStateHandle` — opaque napi class wrapping
//! [`moonproof_ledger::onchain_runtime::state::ContractState`] with sync ledger
//! readers.
//!
//! Generated TypeScript reaches for the `read_*_field` methods to
//! produce typed `Ledger` accessors. Decoding happens entirely on
//! the native side via [`moonproof_runtime::ledger`] +
//! [`moonproof_runtime::walker`] — no JS-side `AtomCursor`, no
//! descriptor format duplication.
//!
//! Schemas are bound to the handle by
//! [`from_bytes_with_schemas`](ContractStateHandle::from_bytes_with_schemas).
//! The schemas come from the executable's parsed-once
//! `Vec<LedgerFieldSchema>` as a [`LedgerSchemas`] handle;
//! `read_cell_field` / `read_map_field` / `read_set_field` /
//! `read_list_field` dispatch by looking up the matching variant — no
//! descriptor JSON crosses the FFI.

use std::sync::Arc;

use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::ir_executable::LedgerFieldSchema;
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime::walker as rt_walker;
use moonproof_runtime_ir::ir::TypeDescriptor;
use napi::bindgen_prelude::*;
use napi_derive::napi;

use crate::napi::runtime_value::RuntimeValue;

// =====================================================================
// Records returned by the readers
// =====================================================================

#[napi(object)]
pub struct MerkleTreeSnapshot {
    pub root: Uint8Array,
    pub height: u32,
}

#[napi(object)]
pub struct HistoricMerkleTreeSnapshot {
    pub live: MerkleTreeSnapshot,
    pub history: Vec<MerkleTreeSnapshot>,
}

#[napi(object)]
pub struct MapEntry {
    pub key: RuntimeValue,
    pub value: RuntimeValue,
}

// =====================================================================
// LedgerSchemas — opaque Arc<Vec<Storage>>
// =====================================================================

/// Opaque handle around the executable's parsed-once
/// `Vec<LedgerFieldSchema>`. JS code only passes it through —
/// `ContractStateHandle.fromBytesWithSchemas` consumes it, no
/// JS-side introspection required.
#[napi]
pub struct LedgerSchemas {
    pub(crate) inner: Arc<Vec<LedgerFieldSchema>>,
}

impl LedgerSchemas {
    pub(crate) fn from_arc(inner: Arc<Vec<LedgerFieldSchema>>) -> Self {
        Self { inner }
    }
}

// =====================================================================
// ContractStateHandle
// =====================================================================

#[napi]
pub struct ContractStateHandle {
    pub(crate) inner: Arc<ContractState<InMemoryDB>>,
    /// `Some(_)` once `fromBytesWithSchemas` has bound the schemas.
    /// `read_cell_field` / `read_map_field` / etc. require schemas to
    /// dispatch.
    schemas: Option<Arc<Vec<LedgerFieldSchema>>>,
}

impl ContractStateHandle {
    pub(crate) fn from_rust(state: ContractState<InMemoryDB>) -> Self {
        Self {
            inner: Arc::new(state),
            schemas: None,
        }
    }

    pub(crate) fn as_inner(&self) -> &ContractState<InMemoryDB> {
        &self.inner
    }
}

#[napi]
impl ContractStateHandle {
    /// Construct from a hex-encoded tagged-serialized `ContractState`.
    /// Schema-less — call `fromHexWithSchemas` to bind ledger schemas
    /// needed by `readCellField` / `readMapField` / etc.
    #[napi(factory)]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        hex_str: String,
    ) -> Result<Self> {
        let bytes = hex::decode(&hex_str)
            .map_err(|e| Error::from_reason(format!("ContractStateHandle::from_hex: {e}")))?;
        Self::from_bytes(Uint8Array::from(bytes))
    }

    /// Construct from tagged-serialized bytes (the indexer's
    /// `contractAction.state` field after hex-decode). Schema-less.
    #[napi(factory)]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Uint8Array,
    ) -> Result<Self> {
        let state: ContractState<InMemoryDB> = tagged_deserialize(&mut bytes.as_ref())
            .map_err(|e| Error::from_reason(format!("ContractStateHandle::from_bytes: {e}")))?;
        Ok(Self {
            inner: Arc::new(state),
            schemas: None,
        })
    }

    /// Construct from tagged-serialized bytes plus the executable's
    /// parsed-once ledger schemas. Required for typed
    /// `readCellField` / `readMapField` / `readSetField` /
    /// `readListField` dispatch.
    #[napi(factory)]
    pub fn from_bytes_with_schemas(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Uint8Array,
        schemas: &LedgerSchemas,
    ) -> Result<Self> {
        let state: ContractState<InMemoryDB> = tagged_deserialize(&mut bytes.as_ref())
            .map_err(|e| {
                Error::from_reason(format!(
                    "ContractStateHandle::from_bytes_with_schemas: {e}"
                ))
            })?;
        Ok(Self {
            inner: Arc::new(state),
            schemas: Some(schemas.inner.clone()),
        })
    }

    /// Hex-encoded variant of `fromBytesWithSchemas`.
    #[napi(factory)]
    pub fn from_hex_with_schemas(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        hex_str: String,
        schemas: &LedgerSchemas,
    ) -> Result<Self> {
        let bytes = hex::decode(&hex_str).map_err(|e| {
            Error::from_reason(format!(
                "ContractStateHandle::from_hex_with_schemas: {e}"
            ))
        })?;
        Self::from_bytes_with_schemas(Uint8Array::from(bytes), schemas)
    }

    #[napi]
    pub fn to_hex(&self) -> Result<String> {
        let mut out = Vec::new();
        tagged_serialize(self.inner.as_ref(), &mut out)
            .map_err(|e| Error::from_reason(format!("ContractStateHandle::to_hex: {e}")))?;
        Ok(hex::encode(out))
    }

    #[napi]
    pub fn to_bytes(&self) -> Result<Uint8Array> {
        let mut out = Vec::new();
        tagged_serialize(self.inner.as_ref(), &mut out)
            .map_err(|e| Error::from_reason(format!("ContractStateHandle::to_bytes: {e}")))?;
        Ok(Uint8Array::from(out))
    }

    /// Read a `Counter`-storage ledger field at `index`. Always 8-byte
    /// unsigned integer; returns `BigInt`. Schema-independent — works
    /// on schema-less handles too.
    #[napi]
    pub fn read_counter_field(&self, index: u32) -> Result<BigInt> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let buf = rt_ledger::counter_atoms(&cell).map_err(rt_err)?;
        let v = rt_walker::walk_counter(&buf).map_err(walker_err)?;
        runtime_int_to_bigint(&v, "Counter")
    }

    /// Read a `Cell<T>`-storage ledger field at `index`. Requires
    /// schemas bound via `fromBytesWithSchemas`.
    #[napi]
    pub fn read_cell_field(&self, index: u32) -> Result<RuntimeValue> {
        let descriptor = self.cell_descriptor(index, "read_cell_field")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let buf = rt_ledger::cell_atoms(&cell).map_err(rt_err)?;
        let v = rt_walker::walk_cell(descriptor, &buf).map_err(walker_err)?;
        Ok(RuntimeValue(v))
    }

    /// Read a `Map<K, V>`-storage ledger field at `index`. Returns one
    /// `MapEntry` per stored key. An empty value buffer (the on-chain
    /// `Set<T>` pattern: `Map<T, Null>`) decodes as
    /// `moonproof_runtime_ir::RuntimeValue::Null`. Requires schemas
    /// bound via `fromBytesWithSchemas`.
    #[napi]
    pub fn read_map_field(&self, index: u32) -> Result<Vec<MapEntry>> {
        let (key_d, value_d) = self.map_descriptors(index, "read_map_field")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::map_entries(&cell).map_err(rt_err)?;
        let mut out = Vec::with_capacity(entries.len());
        for (k_buf, v_buf) in &entries {
            let k_v = rt_walker::walk_cell(key_d, k_buf).map_err(walker_err)?;
            let v_v = if v_buf.atoms.is_empty() {
                moonproof_runtime_ir::RuntimeValue::Null
            } else {
                rt_walker::walk_cell(value_d, v_buf).map_err(walker_err)?
            };
            out.push(MapEntry {
                key: RuntimeValue(k_v),
                value: RuntimeValue(v_v),
            });
        }
        Ok(out)
    }

    /// Read a `Set<T>`-storage ledger field at `index`. Requires
    /// schemas bound via `fromBytesWithSchemas`.
    #[napi]
    pub fn read_set_field(&self, index: u32) -> Result<Vec<RuntimeValue>> {
        let descriptor = self.collection_descriptor(index, "read_set_field", SchemaKind::Set)?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::set_entries(&cell).map_err(rt_err)?;
        let mut out = Vec::with_capacity(entries.len());
        for buf in &entries {
            let v = rt_walker::walk_cell(descriptor, buf).map_err(walker_err)?;
            out.push(RuntimeValue(v));
        }
        Ok(out)
    }

    /// Read a `List<T>`-storage ledger field at `index`. Requires
    /// schemas bound via `fromBytesWithSchemas`.
    #[napi]
    pub fn read_list_field(&self, index: u32) -> Result<Vec<RuntimeValue>> {
        let descriptor = self.collection_descriptor(index, "read_list_field", SchemaKind::List)?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let entries = rt_ledger::list_entries(&cell).map_err(rt_err)?;
        let mut out = Vec::with_capacity(entries.len());
        for buf in &entries {
            let v = if buf.atoms.is_empty() {
                moonproof_runtime_ir::RuntimeValue::Null
            } else {
                rt_walker::walk_cell(descriptor, buf).map_err(walker_err)?
            };
            out.push(RuntimeValue(v));
        }
        Ok(out)
    }

    /// Read a `MerkleTree<depth, T>`-storage ledger field at `index`.
    /// Schema-independent.
    #[napi]
    pub fn read_merkle_tree_field(&self, index: u32) -> Result<MerkleTreeSnapshot> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let snap = rt_ledger::merkle_tree_snapshot(&cell).map_err(rt_err)?;
        Ok(MerkleTreeSnapshot {
            root: Uint8Array::from(snap.root),
            height: u32::from(snap.height),
        })
    }

    /// Read a `HistoricMerkleTree<depth, T>`-storage ledger field at
    /// `index`. Schema-independent.
    #[napi]
    pub fn read_historic_merkle_tree_field(
        &self,
        index: u32,
    ) -> Result<HistoricMerkleTreeSnapshot> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let snap = rt_ledger::historic_merkle_tree_snapshot(&cell).map_err(rt_err)?;
        Ok(HistoricMerkleTreeSnapshot {
            live: MerkleTreeSnapshot {
                root: Uint8Array::from(snap.live.root),
                height: u32::from(snap.live.height),
            },
            history: snap
                .history
                .into_iter()
                .map(|m| MerkleTreeSnapshot {
                    root: Uint8Array::from(m.root),
                    height: u32::from(m.height),
                })
                .collect(),
        })
    }

    /// Untyped read — returns the inline `StateValue` at `index`
    /// reified as a `RuntimeValue` via the descriptor walker. Useful
    /// for tooling / introspection where the caller passes the
    /// descriptor JSON externally. Independent of bound schemas.
    #[napi]
    pub fn project_field_as_runtime_value(
        &self,
        index: u32,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        descriptor_json: String,
    ) -> Result<RuntimeValue> {
        let descriptor: TypeDescriptor =
            serde_json::from_str(&descriptor_json).map_err(|e| {
                Error::from_reason(format!("parse descriptor JSON: {e}"))
            })?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize).map_err(rt_err)?;
        let buf = rt_ledger::cell_atoms(&cell).map_err(rt_err)?;
        let v = rt_walker::walk_cell(&descriptor, &buf).map_err(walker_err)?;
        Ok(RuntimeValue(v))
    }
}

// =====================================================================
// Schema lookup helpers
// =====================================================================

#[derive(Clone, Copy)]
enum SchemaKind {
    Set,
    List,
}

impl ContractStateHandle {
    fn schema_at(&self, index: u32, what: &'static str) -> Result<&LedgerFieldSchema> {
        let schemas = self.schemas.as_deref().ok_or_else(|| {
            Error::from_reason(format!(
                "{what}: ContractStateHandle has no schemas bound — \
                 construct via ContractStateHandle.fromBytesWithSchemas"
            ))
        })?;
        schemas.get(index as usize).ok_or_else(|| {
            Error::from_reason(format!(
                "{what}: ledger field index {index} out of range \
                 (handle has {} schemas)",
                schemas.len()
            ))
        })
    }

    fn cell_descriptor(&self, index: u32, what: &'static str) -> Result<&TypeDescriptor> {
        match self.schema_at(index, what)? {
            LedgerFieldSchema::Cell { of } => Ok(of),
            other => Err(Error::from_reason(format!(
                "{what}: expected `Cell` storage at index {index}, got `{}`",
                other.kind()
            ))),
        }
    }

    fn map_descriptors(
        &self,
        index: u32,
        what: &'static str,
    ) -> Result<(&TypeDescriptor, &TypeDescriptor)> {
        match self.schema_at(index, what)? {
            LedgerFieldSchema::Map { key, value } => Ok((key, value)),
            other => Err(Error::from_reason(format!(
                "{what}: expected `Map` storage at index {index}, got `{}`",
                other.kind()
            ))),
        }
    }

    fn collection_descriptor(
        &self,
        index: u32,
        what: &'static str,
        kind: SchemaKind,
    ) -> Result<&TypeDescriptor> {
        let s = self.schema_at(index, what)?;
        match (s, &kind) {
            (LedgerFieldSchema::Set { of }, SchemaKind::Set)
            | (LedgerFieldSchema::List { of }, SchemaKind::List) => Ok(of),
            (other, _) => {
                let expected = match kind {
                    SchemaKind::Set => "Set",
                    SchemaKind::List => "List",
                };
                Err(Error::from_reason(format!(
                    "{what}: expected `{expected}` storage at index {index}, got `{}`",
                    other.kind()
                )))
            }
        }
    }
}

// =====================================================================
// Helpers
// =====================================================================

fn rt_err(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

fn walker_err(e: impl std::fmt::Display) -> Error {
    Error::from_reason(e.to_string())
}

fn runtime_int_to_bigint(
    v: &moonproof_runtime_ir::RuntimeValue,
    what: &'static str,
) -> Result<BigInt> {
    match v {
        moonproof_runtime_ir::RuntimeValue::Int(i) => Ok(BigInt::from(*i)),
        other => Err(Error::from_reason(format!(
            "expected {what} to project as Int, got {other:?}"
        ))),
    }
}
