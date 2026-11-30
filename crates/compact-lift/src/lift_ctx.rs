//! Per-contract lift context: the descriptor table plus the ledger
//! layout, indexed for the `field` / `adt` / `result-type` annotations
//! the IR attaches to each ledger op.

use moonproof_runtime_ir::ir::{LedgerField, Storage, TypeDescriptor};

use crate::descriptors::Descriptors;

pub struct LiftCtx<'a> {
    pub descriptors: &'a Descriptors,
    pub ledger: &'a [LedgerField],
    /// `_folder_N` / `_mapper_N` method name → loop length, for lifting
    /// fold / map calls (the length is erased from the call site).
    pub folders: std::collections::HashMap<String, u32>,
    /// Native wrapper method name (`_ecAdd_0`) → the `internal-uniq` of
    /// the native it lifts to, which every call site carries.
    pub natives: std::collections::HashMap<String, u64>,
    /// Each circuit method's `internal-uniq`, by method name (`_left_0`):
    /// what a call names when one source name has several definitions.
    pub circuits: std::collections::HashMap<String, u64>,
    /// Declared contract types, which a cross-contract call names by
    /// interface.
    pub contract_types: Vec<TypeDescriptor>,
}

impl<'a> LiftCtx<'a> {
    #[must_use]
    pub fn new(descriptors: &'a Descriptors, ledger: &'a [LedgerField]) -> Self {
        Self {
            descriptors,
            ledger,
            folders: std::collections::HashMap::new(),
            natives: std::collections::HashMap::new(),
            circuits: std::collections::HashMap::new(),
            contract_types: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_contract_types(mut self, contract_types: Vec<TypeDescriptor>) -> Self {
        self.contract_types = contract_types;
        self
    }

    #[must_use]
    pub fn with_folders(mut self, folders: std::collections::HashMap<String, u32>) -> Self {
        self.folders = folders;
        self
    }

    #[must_use]
    pub fn with_natives(mut self, natives: std::collections::HashMap<String, u64>) -> Self {
        self.natives = natives;
        self
    }

    #[must_use]
    pub fn with_circuits(mut self, circuits: std::collections::HashMap<String, u64>) -> Self {
        self.circuits = circuits;
        self
    }

    /// Ledger field at a leaf index (the value an `idx` align step
    /// descends by).
    #[must_use]
    pub fn field_at(&self, index: u32) -> Option<&'a LedgerField> {
        self.ledger.iter().find(|f| f.leaf_index() == index)
    }

    /// Resolve a ledger field by matching the longest prefix of `aligns`
    /// against declared `LedgerField.index` paths (handles both flat `[i]`
    /// and nested module `[m, i, …]` layouts).
    #[must_use]
    pub fn field_by_align_prefix(&self, aligns: &[u32]) -> Option<&'a LedgerField> {
        self.ledger
            .iter()
            .filter(|f| !f.index.is_empty() && aligns.starts_with(&f.index))
            .max_by_key(|f| f.index.len())
            .or_else(|| aligns.first().and_then(|&i| self.field_at(i)))
    }

    /// The `adt` tag (`Cell` / `Set` / `Counter` / …) for a ledger field.
    #[must_use]
    pub fn adt_of(storage: &Storage) -> &'static str {
        storage.kind()
    }

    /// The element type a `read` / `member` yields for a storage shape.
    #[must_use]
    pub fn read_result_type(storage: &Storage) -> TypeDescriptor {
        match storage {
            Storage::Cell { of } => of.clone(),
            // member/size project to Boolean / Uint at the op level; the
            // caller overrides where the op dictates a different result.
            Storage::Counter => TypeDescriptor::Uint {
                maxval: moonproof_runtime_ir::ir::IntLit::from_u128(u128::from(u64::MAX)),
                alignment_bytes: None,
            },
            Storage::Map { value, .. } => value.clone(),
            Storage::Set { .. }
            | Storage::List { .. }
            | Storage::MerkleTree { .. }
            | Storage::HistoricMerkleTree { .. } => TypeDescriptor::Boolean,
        }
    }
}
