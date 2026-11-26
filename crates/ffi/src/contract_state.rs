//! `ContractStateHandle` — opaque Object wrapping
//! [`moonproof_ledger::onchain_runtime::state::ContractState`] with sync ledger
//! readers.
//!
//! Codegen-emitted host code reaches for the `read_*_field` methods to
//! produce typed `Ledger` accessors. Decoding happens entirely on the
//! native side via [`moonproof_runtime::ledger`] +
//! [`moonproof_runtime::walker`] — no host-side `AtomCursor`, no
//! descriptor format duplication.
//!
//! Schemas are bound to the handle by
//! [`from_bytes_with_schemas`](ContractStateHandle::from_bytes_with_schemas).
//! The schemas come from the executable's parsed-once
//! `Vec<LedgerFieldSchema>` as a [`LedgerSchemasHandle`]; `read_cell_field`
//! / `read_map_field` / `read_set_field` / `read_list_field` dispatch by
//! looking up the matching variant — no descriptor JSON crosses the FFI.
//!
//! `Counter` cells project as decimal strings (`UniFFI` bindings have no
//! native u128). Map / Set / List entries project through the walker
//! as `RuntimeValue`.

use std::sync::Arc;

use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_runtime::ir_executable::LedgerFieldSchema;
use moonproof_runtime::ledger as rt_ledger;
use moonproof_runtime::walker as rt_walker;
use moonproof_runtime_ir::ir::TypeDescriptor;
use moonproof_runtime_ir::RuntimeValue as IrValue;

use crate::error::RuntimeError;
use crate::runtime_value::RuntimeValue;

// =====================================================================
// Records returned by the readers
// =====================================================================

#[derive(Clone, uniffi::Record)]
pub struct MerkleTreeSnapshot {
    pub root: Vec<u8>,
    pub height: u32,
}

#[derive(Clone, uniffi::Record)]
pub struct HistoricMerkleTreeSnapshot {
    pub live: MerkleTreeSnapshot,
    pub history: Vec<MerkleTreeSnapshot>,
}

#[derive(Clone, uniffi::Record)]
pub struct MapEntry {
    pub key: RuntimeValue,
    pub value: RuntimeValue,
}

// =====================================================================
// LedgerSchemasHandle — opaque Arc<Vec<Storage>>
// =====================================================================

/// Opaque handle around the parsed-once `Vec<LedgerFieldSchema>` an
/// `IrExecutable` carries. Hosts only pass it through —
/// `ContractStateHandle::from_bytes_with_schemas` consumes it, no
/// introspection needed.
#[derive(uniffi::Object)]
pub struct LedgerSchemasHandle {
    inner: Arc<Vec<LedgerFieldSchema>>,
}

impl LedgerSchemasHandle {
    pub fn from_arc(inner: Arc<Vec<LedgerFieldSchema>>) -> Arc<Self> {
        Arc::new(Self { inner })
    }

    pub fn schemas(&self) -> &[LedgerFieldSchema] {
        &self.inner
    }
}

// =====================================================================
// ContractStateHandle
// =====================================================================

#[derive(uniffi::Object)]
pub struct ContractStateHandle {
    pub(crate) inner: Arc<ContractState<InMemoryDB>>,
    /// `Some(_)` once `from_bytes_with_schemas` has bound the
    /// schemas. `read_cell_field` / `read_map_field` / etc. require
    /// schemas to dispatch.
    schemas: Option<Arc<Vec<LedgerFieldSchema>>>,
}

impl ContractStateHandle {
    pub fn from_rust(state: ContractState<InMemoryDB>) -> Self {
        Self {
            inner: Arc::new(state),
            schemas: None,
        }
    }

    pub fn as_inner(&self) -> &ContractState<InMemoryDB> {
        &self.inner
    }
}

#[uniffi::export]
impl ContractStateHandle {
    /// Construct from a hex-encoded tagged-serialized `ContractState`.
    /// Schema-less — call `from_hex_with_schemas` to bind ledger
    /// schemas needed by `read_cell_field` / `read_map_field` / etc.
    #[uniffi::constructor]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        hex_str: String,
    ) -> Result<Arc<Self>, RuntimeError> {
        let bytes = hex::decode(&hex_str)
            .map_err(|e| RuntimeError::runtime(format!("ContractStateHandle.from_hex: {e}")))?;
        Self::from_bytes(bytes)
    }

    /// Construct from tagged-serialized bytes. Schema-less.
    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        bytes: Vec<u8>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let state: ContractState<InMemoryDB> = tagged_deserialize(&mut bytes.as_slice())
            .map_err(|e| RuntimeError::runtime(format!("ContractStateHandle.from_bytes: {e}")))?;
        Ok(Arc::new(Self {
            inner: Arc::new(state),
            schemas: None,
        }))
    }

    /// Construct from tagged-serialized bytes plus the executable's
    /// parsed-once ledger schemas. Required for typed
    /// `read_cell_field` / `read_map_field` / `read_set_field` /
    /// `read_list_field` dispatch.
    #[uniffi::constructor]
    pub fn from_bytes_with_schemas(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        bytes: Vec<u8>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        schemas: Arc<LedgerSchemasHandle>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let state: ContractState<InMemoryDB> = tagged_deserialize(&mut bytes.as_slice())
            .map_err(|e| {
                RuntimeError::runtime(format!(
                    "ContractStateHandle.from_bytes_with_schemas: {e}"
                ))
            })?;
        Ok(Arc::new(Self {
            inner: Arc::new(state),
            schemas: Some(schemas.inner.clone()),
        }))
    }

    /// Hex-encoded variant of [`from_bytes_with_schemas`].
    #[uniffi::constructor]
    pub fn from_hex_with_schemas(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        hex_str: String,
        schemas: Arc<LedgerSchemasHandle>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let bytes = hex::decode(&hex_str).map_err(|e| {
            RuntimeError::runtime(format!("ContractStateHandle.from_hex_with_schemas: {e}"))
        })?;
        Self::from_bytes_with_schemas(bytes, schemas)
    }

    pub fn to_hex(&self) -> Result<String, RuntimeError> {
        let mut out = Vec::new();
        tagged_serialize(self.inner.as_ref(), &mut out)
            .map_err(|e| RuntimeError::runtime(format!("ContractStateHandle.to_hex: {e}")))?;
        Ok(hex::encode(out))
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, RuntimeError> {
        let mut out = Vec::new();
        tagged_serialize(self.inner.as_ref(), &mut out)
            .map_err(|e| RuntimeError::runtime(format!("ContractStateHandle.to_bytes: {e}")))?;
        Ok(out)
    }

    /// Read a `Counter`-storage ledger field at `index`. Returns the
    /// counter value as a decimal string (`UniFFI` bindings have no
    /// native u128). Schema-independent — works on schema-less
    /// handles too.
    pub fn read_counter_field(&self, index: u32) -> Result<String, RuntimeError> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize)?;
        let buf = rt_ledger::counter_atoms(&cell)?;
        let v = rt_walker::walk_counter(&buf)?;
        runtime_int_to_decimal(&v, "Counter")
    }

    /// Read a `Cell<T>`-storage ledger field at `index`. Requires
    /// schemas bound via [`from_bytes_with_schemas`].
    pub fn read_cell_field(&self, index: u32) -> Result<RuntimeValue, RuntimeError> {
        let descriptor = self.cell_descriptor(index, "read_cell_field")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize)?;
        let buf = rt_ledger::cell_atoms(&cell)?;
        let v = rt_walker::walk_cell(descriptor, &buf)?;
        Ok(v.into())
    }

    /// Read a `Map<K, V>`-storage ledger field at `index`. Returns one
    /// `MapEntry` per stored key. Empty value buffer (the on-chain
    /// `Set<T>` = `Map<T, Null>` pattern) decodes as `Null`. Requires
    /// schemas bound via [`from_bytes_with_schemas`].
    pub fn read_map_field(&self, index: u32) -> Result<Vec<MapEntry>, RuntimeError> {
        let (key_d, value_d) = self.map_descriptors(index, "read_map_field")?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize)?;
        let entries = rt_ledger::map_entries(&cell)?;
        let mut out = Vec::with_capacity(entries.len());
        for (k_buf, v_buf) in &entries {
            let k_v = rt_walker::walk_cell(key_d, k_buf)?;
            let v_v = if v_buf.atoms.is_empty() {
                IrValue::Null
            } else {
                rt_walker::walk_cell(value_d, v_buf)?
            };
            out.push(MapEntry {
                key: k_v.into(),
                value: v_v.into(),
            });
        }
        Ok(out)
    }

    /// Read a `Set<T>`-storage ledger field at `index`. Requires
    /// schemas bound via [`from_bytes_with_schemas`].
    pub fn read_set_field(&self, index: u32) -> Result<Vec<RuntimeValue>, RuntimeError> {
        let descriptor = self.collection_descriptor(index, "read_set_field", SchemaKind::Set)?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize)?;
        let entries = rt_ledger::set_entries(&cell)?;
        let mut out = Vec::with_capacity(entries.len());
        for buf in &entries {
            let v = rt_walker::walk_cell(descriptor, buf)?;
            out.push(v.into());
        }
        Ok(out)
    }

    /// Read a `List<T>`-storage ledger field at `index`. Requires
    /// schemas bound via [`from_bytes_with_schemas`].
    pub fn read_list_field(&self, index: u32) -> Result<Vec<RuntimeValue>, RuntimeError> {
        let descriptor = self.collection_descriptor(index, "read_list_field", SchemaKind::List)?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize)?;
        let entries = rt_ledger::list_entries(&cell)?;
        let mut out = Vec::with_capacity(entries.len());
        for buf in &entries {
            let v = if buf.atoms.is_empty() {
                IrValue::Null
            } else {
                rt_walker::walk_cell(descriptor, buf)?
            };
            out.push(v.into());
        }
        Ok(out)
    }

    /// Read a `MerkleTree<depth, T>`-storage ledger field at `index`.
    /// Schema-independent.
    pub fn read_merkle_tree_field(
        &self,
        index: u32,
    ) -> Result<MerkleTreeSnapshot, RuntimeError> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize)?;
        let snap = rt_ledger::merkle_tree_snapshot(&cell)?;
        Ok(MerkleTreeSnapshot {
            root: snap.root,
            height: u32::from(snap.height),
        })
    }

    /// Read a `HistoricMerkleTree<depth, T>`-storage ledger field at
    /// `index`. Schema-independent.
    pub fn read_historic_merkle_tree_field(
        &self,
        index: u32,
    ) -> Result<HistoricMerkleTreeSnapshot, RuntimeError> {
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize)?;
        let snap = rt_ledger::historic_merkle_tree_snapshot(&cell)?;
        Ok(HistoricMerkleTreeSnapshot {
            live: MerkleTreeSnapshot {
                root: snap.live.root,
                height: u32::from(snap.live.height),
            },
            history: snap
                .history
                .into_iter()
                .map(|m| MerkleTreeSnapshot {
                    root: m.root,
                    height: u32::from(m.height),
                })
                .collect(),
        })
    }

    /// Untyped read — returns the inline `StateValue` at `index`
    /// reified via the ad-hoc descriptor JSON the caller supplies.
    /// Independent of bound schemas; useful for tooling / introspection.
    pub fn project_field_as_runtime_value(
        &self,
        index: u32,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        descriptor_json: String,
    ) -> Result<RuntimeValue, RuntimeError> {
        let descriptor: TypeDescriptor = serde_json::from_str(&descriptor_json).map_err(|e| {
            RuntimeError::runtime(format!("parse descriptor JSON: {e}"))
        })?;
        let cell = rt_ledger::field_at(self.inner.as_ref(), index as usize)?;
        let buf = rt_ledger::cell_atoms(&cell)?;
        let v = rt_walker::walk_cell(&descriptor, &buf)?;
        Ok(v.into())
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
    fn schema_at(&self, index: u32, what: &'static str) -> Result<&LedgerFieldSchema, RuntimeError> {
        let schemas = self.schemas.as_deref().ok_or_else(|| {
            RuntimeError::runtime(format!(
                "{what}: ContractStateHandle has no schemas bound — \
                 construct via ContractStateHandle.from_bytes_with_schemas"
            ))
        })?;
        schemas.get(index as usize).ok_or_else(|| {
            RuntimeError::runtime(format!(
                "{what}: ledger field index {index} out of range \
                 (handle has {} schemas)",
                schemas.len()
            ))
        })
    }

    fn cell_descriptor(
        &self,
        index: u32,
        what: &'static str,
    ) -> Result<&TypeDescriptor, RuntimeError> {
        match self.schema_at(index, what)? {
            LedgerFieldSchema::Cell { of } => Ok(of),
            other => Err(RuntimeError::runtime(format!(
                "{what}: expected `Cell` storage at index {index}, got `{}`",
                other.kind()
            ))),
        }
    }

    fn map_descriptors(
        &self,
        index: u32,
        what: &'static str,
    ) -> Result<(&TypeDescriptor, &TypeDescriptor), RuntimeError> {
        match self.schema_at(index, what)? {
            LedgerFieldSchema::Map { key, value } => Ok((key, value)),
            other => Err(RuntimeError::runtime(format!(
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
    ) -> Result<&TypeDescriptor, RuntimeError> {
        let s = self.schema_at(index, what)?;
        match (s, kind) {
            (LedgerFieldSchema::Set { of }, SchemaKind::Set)
            | (LedgerFieldSchema::List { of }, SchemaKind::List) => Ok(of),
            (other, _) => {
                let expected = match kind {
                    SchemaKind::Set => "Set",
                    SchemaKind::List => "List",
                };
                Err(RuntimeError::runtime(format!(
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

fn runtime_int_to_decimal(v: &IrValue, what: &'static str) -> Result<String, RuntimeError> {
    match v {
        IrValue::Int(i) => Ok(i.to_string()),
        other => Err(RuntimeError::runtime(format!(
            "expected {what} to project as Int, got {other:?}"
        ))),
    }
}
