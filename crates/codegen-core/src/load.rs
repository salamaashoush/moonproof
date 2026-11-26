//! [`load_typed_contract_ir`] — single entry point that reads
//! `runtime-ir.cbor`, type-maps every descriptor, attaches the
//! content-addressed manifest, and returns the [`TypedContractIR`]
//! bundle emitters consume.

use std::path::Path;
use std::sync::Arc;

use crate::error::{CodegenError, Result};
use crate::ir::TypedContractIR;
use crate::manifest::ContentAddressedManifest;
use crate::types::{Resolver, TypesTable};

/// Load + type-map a contract directory.
///
/// `contract_dir` is expected to contain:
/// - `runtime-ir.cbor` (canonical input — the only required artifact)
/// - `keys/<circuit>.{prover,verifier}` (one per provable circuit)
/// - `zkir/<circuit>.bzkir`
/// - `manifest.toml` (optional; computed on the fly if absent)
///
/// `contract_name` is the user-facing identifier (the `[contracts.<name>]`
/// key) — drives generated module + struct names.
pub fn load_typed_contract_ir(contract_name: &str, contract_dir: &Path) -> Result<TypedContractIR> {
    // compactc writes `runtime-ir.cbor` under `<out>/compiler/`; the
    // committed fixtures put it at `<out>/`.  Accept both.
    let nested = contract_dir.join("compiler").join("runtime-ir.cbor");
    let flat = contract_dir.join("runtime-ir.cbor");
    let ir_path = if nested.exists() {
        nested
    } else if flat.exists() {
        flat
    } else {
        return Err(CodegenError::NoRuntimeIr(contract_dir.to_path_buf()));
    };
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
        project_name: String::new(),
        runtime_ir: Arc::new(runtime_ir),
        descriptor_bindings,
        manifest,
    })
}

/// Same as [`load_typed_contract_ir`] but takes the runtime-ir CBOR
/// inline.  Useful for tests + for build-script helpers that already
/// have the bytes in memory.
pub fn load_typed_contract_ir_from_bytes(
    contract_name: &str,
    contract_dir: &Path,
    runtime_ir_cbor: &[u8],
) -> Result<TypedContractIR> {
    let runtime_ir = moonproof_runtime_ir::from_cbor_slice(runtime_ir_cbor)?;
    let manifest = ContentAddressedManifest::load_or_compute(
        contract_dir,
        &runtime_ir.constructor.register_operations,
    )?;
    typed_contract_ir(contract_name, runtime_ir, manifest)
}

/// The typed view of a decoded runtime IR, with the manifest its keys
/// came with.
///
/// # Errors
///
/// When a type descriptor in the IR does not resolve.
pub fn typed_contract_ir(
    contract_name: &str,
    runtime_ir: moonproof_runtime_ir::RuntimeIr,
    manifest: ContentAddressedManifest,
) -> Result<TypedContractIR> {
    let table = TypesTable::load();
    let mut resolver = Resolver::new(&table);
    let descriptor_bindings = resolver.resolve_descriptor_table(&runtime_ir.descriptors)?;
    Ok(TypedContractIR {
        contract_name: contract_name.to_owned(),
        project_name: String::new(),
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
        assert!(
            (moonproof_runtime_ir::loader::MIN_SCHEMA_VERSION
                ..=moonproof_runtime_ir::loader::SUPPORTED_SCHEMA_VERSION)
                .contains(&t.runtime_ir.schema_version),
            "fixture schema {} outside the supported range",
            t.runtime_ir.schema_version,
        );
        assert_eq!(
            t.descriptor_bindings.len(),
            t.runtime_ir.descriptors.len(),
            "every descriptor resolved",
        );
        assert!(t.manifest.verifier_keys.contains_key("increment"));
    }
}
