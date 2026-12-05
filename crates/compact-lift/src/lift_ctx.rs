//! Per-contract lift context: the descriptor table plus the ledger
//! layout, indexed for the `field` / `adt` / `result-type` annotations
//! the IR attaches to each ledger op.

use moonproof_ir::ir::{LedgerField, Storage, TypeDescriptor};

use crate::descriptors::Descriptors;
use crate::source_map::Locator;

pub struct LiftCtx<'a> {
    pub descriptors: &'a Descriptors,
    pub ledger: &'a [LedgerField],
    /// Lifting an emit's op-array, whose payload operand is an expression
    /// the emit evaluates itself into [`moonproof_ir::EMIT_PAYLOAD_VAR`].
    pub emit: bool,
    /// Where emitted JS came from in the Compact source, when compactc's
    /// source map is at hand.
    pub locator: Option<&'a Locator<'a>>,
}

impl<'a> LiftCtx<'a> {
    #[must_use]
    pub fn new(descriptors: &'a Descriptors, ledger: &'a [LedgerField]) -> Self {
        Self {
            descriptors,
            ledger,
            emit: false,
            locator: None,
        }
    }

    /// This context, placing what it lifts with `locator`.
    #[must_use]
    pub(crate) fn with_locator(self, locator: Option<&'a Locator<'a>>) -> Self {
        Self { locator, ..self }
    }

    /// This context, lifting an emit's op-array.
    #[must_use]
    pub fn for_emit(&self) -> Self {
        Self {
            descriptors: self.descriptors,
            ledger: self.ledger,
            emit: true,
            locator: self.locator,
        }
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
                maxval: moonproof_ir::ir::IntLit::from_u128(u128::from(u64::MAX)),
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
