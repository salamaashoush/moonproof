//! [`load_typed_contract_ir`] — Stage-1 entry point.
//!
//! Reads `runtime-ir.json` from a contract directory, parses it via
//! [`moonproof_runtime_ir::from_path`], runs the type-mapping
//! [`Resolver`](crate::types::Resolver), loads or computes the
//! content-addressed manifest, and bundles everything into a
//! [`TypedContractIR`].

use std::path::Path;
use std::sync::Arc;

use crate::error::{CodegenError, Result};
use crate::ir::TypedContractIR;
use crate::manifest::ContentAddressedManifest;
use crate::types::{Resolver, TypesTable};

/// Load + type-map a contract directory.
///
/// `contract_dir` is expected to contain:
/// - `runtime-ir.json` (canonical input — the only required artifact)
/// - `keys/<circuit>.{prover,verifier}` (one per provable circuit)
/// - `zkir/<circuit>.bzkir`
/// - `manifest.toml` (optional; computed on the fly if absent)
///
/// `contract_name` is the user-facing identifier (the `[contracts.<name>]`
/// key) — drives generated module + struct names.
pub fn load_typed_contract_ir(contract_name: &str, contract_dir: &Path) -> Result<TypedContractIR> {
    let ir_path = contract_dir.join("runtime-ir.json");
    if !ir_path.exists() {
        return Err(CodegenError::NoRuntimeIr(contract_dir.to_path_buf()));
    }
    let runtime_ir = moonproof_runtime_ir::from_path(&ir_path)?;
    let table = TypesTable::load();
    let mut resolver = Resolver::new(&table);
    let descriptor_bindings = resolver.resolve_descriptor_table(&runtime_ir.descriptors)?;
    let manifest = ContentAddressedManifest::load_or_compute(
        contract_dir,
        &runtime_ir.constructor.register_operations,
    )?;
    Ok(TypedContractIR {
        contract_name: contract_name.to_owned(),
        runtime_ir: Arc::new(runtime_ir),
        descriptor_bindings,
        manifest,
    })
}

/// Same as [`load_typed_contract_ir`] but takes the runtime-ir JSON
/// inline.  Useful for tests + for the build.rs helper that already
/// has the bytes in memory.
pub fn load_typed_contract_ir_from_json(
    contract_name: &str,
    contract_dir: &Path,
    runtime_ir_json: &str,
) -> Result<TypedContractIR> {
    let runtime_ir = moonproof_runtime_ir::from_json_str(runtime_ir_json)?;
    let table = TypesTable::load();
    let mut resolver = Resolver::new(&table);
    let descriptor_bindings = resolver.resolve_descriptor_table(&runtime_ir.descriptors)?;
    let manifest = ContentAddressedManifest::load_or_compute(
        contract_dir,
        &runtime_ir.constructor.register_operations,
    )?;
    Ok(TypedContractIR {
        contract_name: contract_name.to_owned(),
        runtime_ir: Arc::new(runtime_ir),
        descriptor_bindings,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture_dir(name: &str) -> PathBuf {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("test-fixtures/contracts");
        p.push(name);
        p
    }

    #[test]
    fn missing_runtime_ir_is_a_typed_error() {
        let tmp = tempfile::TempDir::new().unwrap();
        let err = load_typed_contract_ir("counter", tmp.path()).unwrap_err();
        assert!(matches!(err, CodegenError::NoRuntimeIr(_)), "{err:?}");
    }

    #[test]
    fn counter_loads_and_resolves_every_descriptor() {
        let dir = fixture_dir("counter");
        let t = load_typed_contract_ir("counter", &dir).unwrap();
        assert_eq!(t.contract_name, "counter");
        assert_eq!(t.runtime_ir.schema_version, 1);
        assert_eq!(
            t.descriptor_bindings.len(),
            t.runtime_ir.descriptors.len(),
            "every descriptor resolved",
        );
        assert!(t.manifest.verifier_keys.contains_key("increment"));
    }
}
