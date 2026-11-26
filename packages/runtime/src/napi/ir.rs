//! Typed introspection over a parsed `runtime-ir.cbor`.
//!
//! Mirrors `crates/sdk-ffi/src/runtime_ir_introspection.rs`. Every
//! named entity in the IR (circuits, witnesses, natives, ledger
//! fields, descriptors) is surfaced typed; the deeply-recursive tail
//! (`TypeDescriptor` / Expression / Statement / `VmInstr`) rides as JSON
//! strings — same architectural trade-off the `UniFFI` surface makes.

use std::sync::Arc;

use moonproof_runtime_ir::{
    from_cbor_slice, ir::Native as RustNative, Argument as RustArgument,
    CircuitBody as RustCircuitBody, LedgerField as RustLedgerField, RuntimeIr,
    TypeDescriptor as RustTypeDescriptor, Witness as RustWitness,
};
use napi::bindgen_prelude::*;
use napi_derive::napi;

fn json<T: serde::Serialize + ?Sized>(value: &T, context: &'static str) -> Result<String> {
    serde_json::to_string(value).map_err(|e| Error::from_reason(format!("{context}: {e}")))
}

// ============================================================================
// Records
// ============================================================================

#[napi(object)]
pub struct ContractMetadata {
    pub schema_version: u32,
    pub compiler_version: String,
    pub language_version: String,
    pub runtime_version: String,
    pub circuit_count: u32,
    pub witness_count: u32,
    pub native_count: u32,
    pub ledger_field_count: u32,
    pub descriptor_count: u32,
    pub external_contract_count: u32,
    pub pure_circuit_count: u32,
}

#[napi(object)]
pub struct ArgumentSignature {
    pub name: String,
    pub type_json: String,
}

#[napi(object)]
pub struct CircuitSignature {
    pub name: String,
    pub internal_name: String,
    pub exported: bool,
    pub pure: bool,
    pub proof: bool,
    pub arguments: Vec<ArgumentSignature>,
    pub result_type_json: String,
}

#[napi(object)]
pub struct WitnessSignature {
    pub name: String,
    pub arguments: Vec<ArgumentSignature>,
    pub result_type_json: String,
}

#[napi(object)]
pub struct NativeSignature {
    pub name: String,
    pub host_symbol: String,
    pub class: String,
    pub arguments: Vec<ArgumentSignature>,
    pub result_type_json: String,
}

#[napi(object)]
pub struct LedgerFieldInfo {
    pub name: String,
    pub exported: bool,
    pub index_json: String,
    pub storage_json: String,
}

#[napi(object)]
pub struct DescriptorEntry {
    pub name: String,
    pub descriptor_json: String,
}

// ============================================================================
// Conversion helpers
// ============================================================================

fn count(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| Error::from_reason(format!("count {n} past u32::MAX")))
}

fn argument_to_ffi(arg: &RustArgument) -> Result<ArgumentSignature> {
    Ok(ArgumentSignature {
        name: arg.name.clone(),
        type_json: json(&arg.arg_type, "ArgumentSignature.type_json")?,
    })
}

fn circuit_to_ffi(c: &RustCircuitBody) -> Result<CircuitSignature> {
    let arguments: Vec<_> = c
        .arguments
        .iter()
        .map(argument_to_ffi)
        .collect::<Result<_>>()?;
    Ok(CircuitSignature {
        name: c.name.clone(),
        internal_name: c.internal_name.clone(),
        exported: c.exported,
        pure: c.pure,
        proof: c.proof,
        arguments,
        result_type_json: json(&c.result_type, "CircuitSignature.result_type_json")?,
    })
}

fn witness_to_ffi(w: &RustWitness) -> Result<WitnessSignature> {
    let arguments: Vec<_> = w
        .arguments
        .iter()
        .map(argument_to_ffi)
        .collect::<Result<_>>()?;
    Ok(WitnessSignature {
        name: w.name.clone(),
        arguments,
        result_type_json: json(&w.result_type, "WitnessSignature.result_type_json")?,
    })
}

fn native_to_ffi(n: &RustNative) -> Result<NativeSignature> {
    let arguments: Vec<_> = n
        .arguments
        .iter()
        .map(argument_to_ffi)
        .collect::<Result<_>>()?;
    Ok(NativeSignature {
        name: n.name.clone(),
        host_symbol: n.host_symbol.clone(),
        class: n.class.clone(),
        arguments,
        result_type_json: json(&n.result_type, "NativeSignature.result_type_json")?,
    })
}

fn ledger_field_to_ffi(f: &RustLedgerField) -> Result<LedgerFieldInfo> {
    Ok(LedgerFieldInfo {
        name: f.name.clone(),
        exported: f.exported,
        index_json: json(&f.index, "LedgerFieldInfo.index_json")?,
        storage_json: json(&f.storage, "LedgerFieldInfo.storage_json")?,
    })
}

// ============================================================================
// RuntimeIrHandle
// ============================================================================

#[napi]
pub struct RuntimeIrHandle {
    inner: Arc<RuntimeIr>,
}

#[napi]
impl RuntimeIrHandle {
    /// Load a `runtime-ir.cbor` from a UTF-8 file path.
    #[napi(factory)]
    pub fn from_path(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        path: String,
    ) -> Result<Self> {
        let bytes = std::fs::read(&path)
            .map_err(|e| Error::from_reason(format!("read {path}: {e}")))?;
        Self::from_cbor(bytes.into())
    }

    /// Parse an in-memory CBOR byte buffer.
    #[napi(factory)]
    pub fn from_cbor(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        bytes: Uint8Array,
    ) -> Result<Self> {
        let inner = from_cbor_slice(&bytes).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// Top-level metadata block.
    #[napi]
    pub fn contract_metadata(&self) -> Result<ContractMetadata> {
        Ok(ContractMetadata {
            schema_version: self.inner.schema_version,
            compiler_version: self.inner.compiler_version.clone(),
            language_version: self.inner.language_version.clone(),
            runtime_version: self.inner.runtime_version.clone(),
            circuit_count: count(self.inner.circuits.len())?,
            witness_count: count(self.inner.witnesses.len())?,
            native_count: count(self.inner.natives.len())?,
            ledger_field_count: count(self.inner.ledger.len())?,
            descriptor_count: count(self.inner.descriptors.len())?,
            external_contract_count: count(self.inner.external_contracts.len())?,
            pure_circuit_count: count(self.inner.pure_circuits.len())?,
        })
    }

    #[napi]
    pub fn compiler_version(&self) -> String {
        self.inner.compiler_version.clone()
    }

    #[napi]
    pub fn schema_version(&self) -> u32 {
        self.inner.schema_version
    }

    #[napi]
    pub fn language_version(&self) -> String {
        self.inner.language_version.clone()
    }

    #[napi]
    pub fn runtime_version(&self) -> String {
        self.inner.runtime_version.clone()
    }

    /// Names of every circuit declared in the IR.
    #[napi]
    pub fn circuit_names(&self) -> Vec<String> {
        self.inner.circuits.iter().map(|c| c.name.clone()).collect()
    }

    /// Names of every witness declared in the IR.
    #[napi]
    pub fn witness_names(&self) -> Vec<String> {
        self.inner
            .witnesses
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }

    /// Names of every ledger field declared in the IR.
    #[napi]
    pub fn ledger_field_names(&self) -> Vec<String> {
        self.inner.ledger.iter().map(|f| f.name.clone()).collect()
    }

    /// Names of every native declared in the IR.
    #[napi]
    pub fn native_names(&self) -> Vec<String> {
        self.inner.natives.iter().map(|n| n.name.clone()).collect()
    }

    /// Names of the exported provable circuits — the subset that
    /// produces proofs.
    #[napi]
    pub fn provable_circuit_ids(&self) -> Vec<String> {
        self.inner
            .circuits
            .iter()
            .filter(|c| c.proof && c.exported)
            .map(|c| c.name.clone())
            .collect()
    }

    /// The full parsed IR re-encoded as JSON — diagnostic /
    /// inspection aid.
    #[napi]
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string(&*self.inner)
            .map_err(|e| napi::Error::from_reason(format!("RuntimeIrHandle.to_json: {e}")))
    }

    /// Typed signatures of every circuit.
    #[napi]
    pub fn circuit_signatures(&self) -> Result<Vec<CircuitSignature>> {
        self.inner.circuits.iter().map(circuit_to_ffi).collect()
    }

    /// Typed signatures of every witness.
    #[napi]
    pub fn witness_signatures(&self) -> Result<Vec<WitnessSignature>> {
        self.inner.witnesses.iter().map(witness_to_ffi).collect()
    }

    /// Typed signatures of every native.
    #[napi]
    pub fn native_signatures(&self) -> Result<Vec<NativeSignature>> {
        self.inner.natives.iter().map(native_to_ffi).collect()
    }

    /// Ledger schema fields.
    #[napi]
    pub fn ledger_fields(&self) -> Result<Vec<LedgerFieldInfo>> {
        self.inner.ledger.iter().map(ledger_field_to_ffi).collect()
    }

    /// Named type descriptors.
    #[napi]
    pub fn descriptor_entries(&self) -> Result<Vec<DescriptorEntry>> {
        self.inner
            .descriptors
            .iter()
            .map(|(name, descriptor)| {
                Ok(DescriptorEntry {
                    name: name.clone(),
                    descriptor_json: json(descriptor, "DescriptorEntry.descriptor_json")?,
                })
            })
            .collect()
    }

    /// Look up a named descriptor.
    #[napi]
    pub fn descriptor_by_name(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        name: String,
    ) -> Result<Option<String>> {
        match self.inner.descriptors.get(&name) {
            None => Ok(None),
            Some(d) => Ok(Some(json(d, "descriptor_by_name")?)),
        }
    }

    /// JSON-encoded constructor block.
    #[napi]
    pub fn constructor_json(&self) -> Result<String> {
        json(&self.inner.constructor, "constructor_json")
    }

    /// Argument signatures for the contract's constructor.
    #[napi]
    pub fn constructor_arguments(&self) -> Result<Vec<ArgumentSignature>> {
        self.inner
            .constructor
            .arguments
            .iter()
            .map(argument_to_ffi)
            .collect()
    }
}

// ============================================================================
// Free helpers — type-descriptor introspection without re-parsing the IR.
// ============================================================================

/// Inspect a JSON-encoded `TypeDescriptor` and return its variant tag
/// — useful for hosts that want to dispatch on the type kind without
/// parsing the entire descriptor tree.
#[napi]
pub fn type_descriptor_kind(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    type_json: String,
) -> Result<String> {
    let descriptor: RustTypeDescriptor = serde_json::from_str(&type_json)
        .map_err(|e| Error::from_reason(format!("type_descriptor_kind parse: {e}")))?;
    Ok(match descriptor {
        RustTypeDescriptor::Boolean => "Boolean",
        RustTypeDescriptor::Field => "Field",
        RustTypeDescriptor::JubjubScalar => "JubjubScalar",
        RustTypeDescriptor::Secp256k1Base => "Secp256k1Base",
        RustTypeDescriptor::Secp256k1Scalar => "Secp256k1Scalar",
        RustTypeDescriptor::Secp256r1Base => "Secp256r1Base",
        RustTypeDescriptor::Secp256r1Scalar => "Secp256r1Scalar",
        RustTypeDescriptor::Curve25519Base => "Curve25519Base",
        RustTypeDescriptor::Curve25519Scalar => "Curve25519Scalar",
        RustTypeDescriptor::JubjubPoint => "JubjubPoint",
        RustTypeDescriptor::Secp256k1Point => "Secp256k1Point",
        RustTypeDescriptor::Secp256r1Point => "Secp256r1Point",
        RustTypeDescriptor::Curve25519Point => "Curve25519Point",
        RustTypeDescriptor::Uint { .. } => "Uint",
        RustTypeDescriptor::Bytes { .. } => "Bytes",
        RustTypeDescriptor::Opaque { .. } => "Opaque",
        RustTypeDescriptor::Vector { .. } => "Vector",
        RustTypeDescriptor::Tuple { .. } => "Tuple",
        RustTypeDescriptor::Struct { .. } => "Struct",
        RustTypeDescriptor::Enum { .. } => "Enum",
        RustTypeDescriptor::Alias { .. } => "Alias",
        RustTypeDescriptor::Contract { .. } => "Contract",
        RustTypeDescriptor::Cell { .. } => "Cell",
        RustTypeDescriptor::Counter => "Counter",
        RustTypeDescriptor::Map { .. } => "Map",
        RustTypeDescriptor::Set { .. } => "Set",
        RustTypeDescriptor::List { .. } => "List",
        RustTypeDescriptor::MerkleTree { .. } => "MerkleTree",
        RustTypeDescriptor::HistoricMerkleTree { .. } => "HistoricMerkleTree",
        RustTypeDescriptor::Unknown => "Unknown",
    }
    .to_string())
}

/// If the JSON-encoded `TypeDescriptor` is a named variant
/// (`Struct` / `Enum` / `Alias` / `Contract` / `Opaque`), return
/// its name; `null` otherwise.
#[napi]
pub fn type_descriptor_name(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    type_json: String,
) -> Result<Option<String>> {
    let descriptor: RustTypeDescriptor = serde_json::from_str(&type_json)
        .map_err(|e| Error::from_reason(format!("type_descriptor_name parse: {e}")))?;
    Ok(match descriptor {
        RustTypeDescriptor::Struct { name, .. }
        | RustTypeDescriptor::Enum { name, .. }
        | RustTypeDescriptor::Alias { name, .. }
        | RustTypeDescriptor::Contract { name, .. } => Some(name),
        RustTypeDescriptor::Opaque { ts_type } => Some(ts_type),
        _ => None,
    })
}
