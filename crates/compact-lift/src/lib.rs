//! Lift the official compactc's `contract/index.js` (plus
//! `compiler/contract-info.json`) into [`moonproof_ir::MoonIr`].
//!
//! compactc's TypeScript backend inlines everything `MoonIr` needs: type
//! descriptors as `new CompactTypeX(...)` constructors, ledger VM-op
//! recipes as the op-arrays passed to `queryLedgerState`, circuit
//! bodies as flat methods. Lifting is a structured transpile of that
//! machine-generated emit, checked against the official compact-runtime
//! by `upstream_conformance` and `cargo xtask compact-corpus`.

mod adt_op;
mod ast_util;
mod circuit;
mod contract;
mod contract_info;
mod descriptors;
mod error;
mod harvest;
mod kernel;
mod lift_ctx;
mod natives;
mod parse;
mod sexp;
mod source_map;
mod typed;
mod types;
mod value_encode;
mod vmops;

pub use contract::{SOURCE_MAP_FILE, TYPED_IR_FILE, lift_from_sources, lift_index_js};
pub use descriptors::Descriptors;
pub use error::{LiftError, Result};

use std::path::Path as StdPath;

/// Lift a stock contract directory and write `contract.mpir`.
pub fn lift_to_cbor(contract_dir: &StdPath, out: &StdPath) -> Result<()> {
    let ir = lift_index_js(contract_dir)?;
    let buf = moonproof_ir::to_cbor_vec(&ir);
    std::fs::write(out, buf).map_err(|source| LiftError::Io {
        path: out.to_path_buf(),
        source,
    })?;
    Ok(())
}
