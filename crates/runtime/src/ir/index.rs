//! Pre-built O(1) lookup tables over a [`RuntimeIr`].
//!
//! Constructed once in [`IrExecutable::new`](crate::IrExecutable::new) so
//! hot-path circuit execution avoids linear scans and candidate `Vec`
//! allocations on every `Expression::Call` and circuit dispatch.

use std::hash::BuildHasherDefault;

use moonproof_runtime_ir::ir::{CircuitBody, Native, RuntimeIr, Witness};
use rustc_hash::FxHashMap;

/// O(1) indices into a [`RuntimeIr`]'s `witnesses`, `natives`, and `circuits`
/// slices. All entries store indices into the owning `RuntimeIr` so the index
/// carries no AST clones and stays cheap to share via `Arc`.
#[derive(Debug, Default)]
pub struct IrIndex {
    witnesses_by_name: FxHashMap<String, usize>,
    natives_by_uniq: FxHashMap<u64, usize>,
    natives_by_name: FxHashMap<String, Vec<usize>>,
    circuits_by_uniq: FxHashMap<u64, usize>,
    circuits_by_name: FxHashMap<String, Vec<usize>>,
}

impl IrIndex {
    /// Build lookup tables for every witness, native, and circuit in `ir`.
    #[must_use]
    pub fn build(ir: &RuntimeIr) -> Self {
        let mut witnesses_by_name =
            FxHashMap::with_capacity_and_hasher(ir.witnesses.len(), BuildHasherDefault::default());
        for (idx, w) in ir.witnesses.iter().enumerate() {
            witnesses_by_name.entry(w.name.clone()).or_insert(idx);
        }

        let mut natives_by_uniq =
            FxHashMap::with_capacity_and_hasher(ir.natives.len(), BuildHasherDefault::default());
        let mut natives_by_name: FxHashMap<String, Vec<usize>> =
            FxHashMap::with_capacity_and_hasher(ir.natives.len(), BuildHasherDefault::default());
        for (idx, n) in ir.natives.iter().enumerate() {
            if let Some(u) = n.internal_uniq {
                natives_by_uniq.insert(u, idx);
            }
            natives_by_name.entry(n.name.clone()).or_default().push(idx);
        }

        let mut circuits_by_uniq =
            FxHashMap::with_capacity_and_hasher(ir.circuits.len(), BuildHasherDefault::default());
        let mut circuits_by_name: FxHashMap<String, Vec<usize>> =
            FxHashMap::with_capacity_and_hasher(ir.circuits.len(), BuildHasherDefault::default());
        for (idx, c) in ir.circuits.iter().enumerate() {
            if let Some(u) = c.internal_uniq {
                circuits_by_uniq.insert(u, idx);
            }
            circuits_by_name
                .entry(c.name.clone())
                .or_default()
                .push(idx);
        }

        Self {
            witnesses_by_name,
            natives_by_uniq,
            natives_by_name,
            circuits_by_uniq,
            circuits_by_name,
        }
    }

    #[inline]
    #[must_use]
    pub fn witness<'ir>(&self, ir: &'ir RuntimeIr, name: &str) -> Option<&'ir Witness> {
        let &idx = self.witnesses_by_name.get(name)?;
        ir.witnesses.get(idx)
    }

    #[inline]
    #[must_use]
    pub fn native_by_uniq<'ir>(&self, ir: &'ir RuntimeIr, uniq: u64) -> Option<&'ir Native> {
        let &idx = self.natives_by_uniq.get(&uniq)?;
        ir.natives.get(idx)
    }

    #[inline]
    #[must_use]
    pub fn native_indices_by_name(&self, name: &str) -> Option<&[usize]> {
        self.natives_by_name.get(name).map(Vec::as_slice)
    }

    #[inline]
    #[must_use]
    pub fn circuit_by_uniq<'ir>(&self, ir: &'ir RuntimeIr, uniq: u64) -> Option<&'ir CircuitBody> {
        let &idx = self.circuits_by_uniq.get(&uniq)?;
        ir.circuits.get(idx)
    }

    #[inline]
    #[must_use]
    pub fn circuit_indices_by_name(&self, name: &str) -> Option<&[usize]> {
        self.circuits_by_name.get(name).map(Vec::as_slice)
    }

    #[inline]
    #[must_use]
    pub fn first_circuit<'ir>(&self, ir: &'ir RuntimeIr, name: &str) -> Option<&'ir CircuitBody> {
        let indices = self.circuits_by_name.get(name)?;
        let &idx = indices.first()?;
        ir.circuits.get(idx)
    }
}
