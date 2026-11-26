//! Lift stock (non-fork) compactc `contract/index.js` emit into
//! [`moonproof_runtime_ir::RuntimeIr`].
//!
//! The upstream Compact compiler's TypeScript backend and the patched
//! fork's runtime-ir backend are sibling lowerings of the same post-
//! analysis IR (`Ltypescript`). Everything the fork serializes to
//! `runtime-ir.cbor` is already inlined in `index.js`: type descriptors
//! as `new CompactTypeX(...)` constructors, ledger VM-op recipes as the
//! op-arrays passed to `queryLedgerState`, circuit bodies as flat
//! methods. Lifting is a structured transpile of machine-generated
//! emit, validated against the fork's CBOR by a differential test.

pub mod adt_op;
pub mod ast_util;
pub mod circuit;
pub mod contract;
pub mod contract_info;
pub mod descriptors;
pub mod error;
pub mod expr;
pub mod infer;
pub mod kernel;
pub mod lift_ctx;
pub mod natives;
pub mod parse;
mod stdlib;
pub mod stmt;
pub mod types;
pub mod value_encode;
pub mod vmops;

pub use contract::lift_index_js;
pub use descriptors::Descriptors;
pub use error::{LiftError, Result};

use std::path::Path as StdPath;

/// Lift a stock contract directory and write `runtime-ir.cbor`.
pub fn lift_to_cbor(contract_dir: &StdPath, out: &StdPath) -> Result<()> {
    let ir = lift_index_js(contract_dir)?;
    let mut buf = Vec::new();
    ciborium::ser::into_writer(&ir, &mut buf).map_err(|e| LiftError::Cbor(e.to_string()))?;
    std::fs::write(out, buf).map_err(|source| LiftError::Io {
        path: out.to_path_buf(),
        source,
    })?;
    Ok(())
}

use std::path::Path;

use oxc_allocator::Allocator;

/// A parsed module together with the lifted descriptor table — the
/// shared front half of every lift. Borrows from `allocator` + `source`,
/// so callers that need the AST keep this alive; callers that only want
/// owned IR data use the free functions below.
pub struct Module<'a> {
    pub program: oxc_ast::ast::Program<'a>,
    pub descriptors: Descriptors,
}

/// Parse + resolve descriptors. The returned [`Module`] borrows the
/// arena and source.
pub fn parse_and_resolve<'a>(
    allocator: &'a Allocator,
    source: &'a str,
    path: &Path,
) -> Result<Module<'a>> {
    let program = parse::parse_module(allocator, source, path)?;
    let descriptors = Descriptors::extract(&program)?;
    Ok(Module {
        program,
        descriptors,
    })
}
