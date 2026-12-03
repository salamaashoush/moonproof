//! Canonical Midnight artifact & `compiler/contract-manifest.json` emitter plus
//! in-process Halo2 keygen helper.

use std::collections::BTreeMap;
use std::path::Path;

use moonproof_runtime_ir::MoonIr;
use rayon::prelude::*;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::error::CompileError;
use crate::lower::{CompiledCircuit, compile_contract_to_zkir};

/// Manifest schema version compatible with `moonproof-contracts` `zk_manifest`.
pub const MANIFEST_VERSION: &str = "1";

/// Complete set of compiled contract artifacts emitted from a [`MoonIr`].
#[derive(Debug, Clone)]
pub struct ContractArtifacts {
    /// Canonical CBOR serialization of the contract's `MoonIr`.
    pub runtime_ir_cbor: Vec<u8>,
    /// Map of circuit name -> canonical pretty-printed ZKIR v3.2 JSON (`zkir/<name>.zkir`).
    pub zkir_json: BTreeMap<String, String>,
    /// Map of circuit name -> tagged binary ZKIR v3 (`zkir/<name>.bzkir`).
    pub bzkir: BTreeMap<String, Vec<u8>>,
    /// Canonical `compiler/contract-manifest.json` v1 with SHA-256 digests and sizes.
    pub manifest_json: String,
}

impl ContractArtifacts {
    /// Write all emitted artifacts to `out_dir` using Midnight's standard directory layout:
    /// - `compiler/contract.mpir`
    /// - `compiler/contract-manifest.json`
    /// - `zkir/<circuit>.zkir`
    /// - `zkir/<circuit>.bzkir`
    pub fn write_to_dir(&self, out_dir: impl AsRef<Path>) -> Result<(), CompileError> {
        let root = out_dir.as_ref();
        let compiler_dir = root.join("compiler");
        let zkir_dir = root.join("zkir");
        std::fs::create_dir_all(&compiler_dir)?;
        std::fs::create_dir_all(&zkir_dir)?;

        std::fs::write(compiler_dir.join("contract.mpir"), &self.runtime_ir_cbor)?;
        std::fs::write(
            compiler_dir.join("contract-manifest.json"),
            self.manifest_json.as_bytes(),
        )?;

        for (circuit, json) in &self.zkir_json {
            std::fs::write(zkir_dir.join(format!("{circuit}.zkir")), json.as_bytes())?;
        }
        for (circuit, bytes) in &self.bzkir {
            std::fs::write(zkir_dir.join(format!("{circuit}.bzkir")), bytes)?;
        }

        Ok(())
    }
}

/// Result of in-process Halo2 key generation for a single ZKIR v3 circuit.
#[cfg(not(feature = "ledger8"))]
#[derive(Debug, Clone)]
pub struct GeneratedCircuitKeys {
    /// Optimal Halo2 circuit size parameter `k`.
    pub k: u8,
    /// Deserialized proving key handle.
    pub prover_key:
        moonproof_ledger::transient_crypto::proofs::ProverKey<moonproof_ledger::zkir_v3::IrSource>,
    /// Deserialized verifier key handle.
    pub verifier_key: moonproof_ledger::transient_crypto::proofs::VerifierKey,
    /// Tagged-serialized prover key bytes (`keys/<circuit>.prover`).
    pub prover_key_bytes: Vec<u8>,
    /// Tagged-serialized verifier key bytes (`keys/<circuit>.verifier`).
    pub verifier_key_bytes: Vec<u8>,
}

/// Compile every exported `proof: true` circuit in `ir` and emit canonical
/// `contract.mpir`, `zkir/<circuit>.zkir`, `zkir/<circuit>.bzkir`, and
/// `compiler/contract-manifest.json` artifacts.
pub fn emit_contract_artifacts(ir: &MoonIr) -> Result<ContractArtifacts, CompileError> {
    let compiled = compile_contract_to_zkir(ir)?;
    emit_contract_artifacts_from_compiled(ir, &compiled, None)
}

/// Build [`ContractArtifacts`] from already-compiled circuits and optional extra
/// key files (`keys/<circuit>.prover`, `keys/<circuit>.verifier`).
pub fn emit_contract_artifacts_from_compiled(
    ir: &MoonIr,
    compiled: &BTreeMap<String, CompiledCircuit>,
    extra_keys: Option<&BTreeMap<String, Vec<u8>>>,
) -> Result<ContractArtifacts, CompileError> {
    let runtime_ir_cbor = moonproof_runtime_ir::to_cbor_vec(ir);

    let entries: Vec<(&String, &CompiledCircuit)> = compiled.iter().collect();
    #[cfg(not(feature = "ledger8"))]
    let formatted: Vec<(String, String, Vec<u8>)> = entries
        .par_iter()
        .map(|(name, circuit)| {
            let json_str = serde_json::to_string_pretty(&circuit.zkir_json).map_err(|e| {
                CompileError::ZkirCodec(format!("failed to format ZKIR JSON for `{name}`: {e}"))
            })?;
            let mut bin = Vec::new();
            moonproof_ledger::serialize::tagged_serialize(&circuit.ir_source, &mut bin).map_err(
                |e| CompileError::Serialize(format!("failed to serialize bzkir for `{name}`: {e}")),
            )?;
            Ok(((*name).clone(), json_str, bin))
        })
        .collect::<Result<Vec<_>, CompileError>>()?;

    #[cfg(feature = "ledger8")]
    let formatted: Vec<(String, String)> = entries
        .par_iter()
        .map(|(name, circuit)| {
            let json_str = serde_json::to_string_pretty(&circuit.zkir_json).map_err(|e| {
                CompileError::ZkirCodec(format!("failed to format ZKIR JSON for `{name}`: {e}"))
            })?;
            Ok(((*name).clone(), json_str))
        })
        .collect::<Result<Vec<_>, CompileError>>()?;

    let mut zkir_json = BTreeMap::new();
    #[cfg_attr(feature = "ledger8", allow(unused_mut))]
    let mut bzkir = BTreeMap::new();

    #[cfg(not(feature = "ledger8"))]
    for (name, json_str, bin) in formatted {
        zkir_json.insert(name.clone(), json_str);
        bzkir.insert(name, bin);
    }

    #[cfg(feature = "ledger8")]
    for (name, json_str) in formatted {
        zkir_json.insert(name, json_str);
    }

    let manifest_json = build_manifest_json(ir, &runtime_ir_cbor, &zkir_json, &bzkir, extra_keys)?;

    Ok(ContractArtifacts {
        runtime_ir_cbor,
        zkir_json,
        bzkir,
        manifest_json,
    })
}

/// Construct a deterministic `compiler/contract-manifest.json` (`manifest-version: "1"`)
/// certifying every emitted file with exact byte size and lowercase SHA-256 hex digest.
pub fn build_manifest_json(
    ir: &MoonIr,
    runtime_ir_cbor: &[u8],
    zkir_json: &BTreeMap<String, String>,
    bzkir: &BTreeMap<String, Vec<u8>>,
    extra_keys: Option<&BTreeMap<String, Vec<u8>>>,
) -> Result<String, CompileError> {
    let mut root = Map::new();
    root.insert(
        "manifest-version".to_owned(),
        Value::String(MANIFEST_VERSION.to_owned()),
    );
    root.insert(
        "compiler-version".to_owned(),
        Value::String(ir.compiler_version.clone()),
    );
    root.insert(
        "language-version".to_owned(),
        Value::String(ir.language_version.clone()),
    );
    root.insert(
        "runtime-version".to_owned(),
        Value::String(ir.runtime_version.clone()),
    );

    // `compiler/` directory (contract.mpir)
    let mut compiler_dir = BTreeMap::new();
    compiler_dir.insert(
        "contract.mpir".to_owned(),
        manifest_file_entry(runtime_ir_cbor),
    );
    root.insert("compiler".to_owned(), manifest_dir_object(compiler_dir));

    // `zkir/` directory (<circuit>.zkir + <circuit>.bzkir)
    let mut zkir_dir = BTreeMap::new();
    for (name, json) in zkir_json {
        zkir_dir.insert(format!("{name}.zkir"), manifest_file_entry(json.as_bytes()));
    }
    for (name, bytes) in bzkir {
        zkir_dir.insert(format!("{name}.bzkir"), manifest_file_entry(bytes));
    }
    root.insert("zkir".to_owned(), manifest_dir_object(zkir_dir));

    // Optional `keys/` directory (<circuit>.prover / <circuit>.verifier)
    if let Some(keys) = extra_keys
        && !keys.is_empty()
    {
        let mut keys_dir = BTreeMap::new();
        for (file_name, bytes) in keys {
            keys_dir.insert(file_name.clone(), manifest_file_entry(bytes));
        }
        root.insert("keys".to_owned(), manifest_dir_object(keys_dir));
    }

    serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|e| CompileError::ZkirCodec(format!("failed to serialize contract manifest: {e}")))
}

fn manifest_file_entry(bytes: &[u8]) -> Value {
    let digest = hex::encode(Sha256::digest(bytes));
    let mut obj = Map::new();
    obj.insert("type".to_owned(), Value::String("file".to_owned()));
    obj.insert(
        "size".to_owned(),
        Value::from(u64::try_from(bytes.len()).unwrap_or(u64::MAX)),
    );
    obj.insert("hash".to_owned(), Value::String(digest));
    Value::Object(obj)
}

fn manifest_dir_object(entries: BTreeMap<String, Value>) -> Value {
    let mut obj = Map::new();
    obj.insert("type".to_owned(), Value::String("directory".to_owned()));
    for (k, v) in entries {
        obj.insert(k, v);
    }
    Value::Object(obj)
}

/// Generate Halo2 prover and verifier keys in-process for a compiled ZKIR v3.2 circuit
/// using the supplied SRS `ParamsProverProvider`.
#[cfg(not(feature = "ledger8"))]
pub async fn keygen_circuit(
    ir_source: &moonproof_ledger::zkir_v3::IrSource,
    params: &impl moonproof_ledger::transient_crypto::proofs::ParamsProverProvider,
) -> Result<GeneratedCircuitKeys, CompileError> {
    use moonproof_ledger::serialize::tagged_serialize;
    use moonproof_ledger::transient_crypto::proofs::Zkir as _;

    let k = ir_source.k();
    let (prover_key, verifier_key) = ir_source
        .keygen(params)
        .await
        .map_err(|e| CompileError::Keygen(format!("ZKIR v3 keygen failed: {e}")))?;

    let mut prover_key_bytes = Vec::new();
    tagged_serialize(&prover_key, &mut prover_key_bytes)
        .map_err(|e| CompileError::Serialize(format!("failed to serialize prover key: {e}")))?;

    let mut verifier_key_bytes = Vec::new();
    tagged_serialize(&verifier_key, &mut verifier_key_bytes)
        .map_err(|e| CompileError::Serialize(format!("failed to serialize verifier key: {e}")))?;

    Ok(GeneratedCircuitKeys {
        k,
        prover_key,
        verifier_key,
        prover_key_bytes,
        verifier_key_bytes,
    })
}
