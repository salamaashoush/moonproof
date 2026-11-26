//! Parsed `runtime-ir.cbor` handle + typed introspection.
//!
//! Mirrors the napi-side `RuntimeIrHandle` (see
//! `packages/runtime/src/napi/ir.rs`). Hosts construct a handle
//! via [`RuntimeIrHandle::from_cbor`] / [`RuntimeIrHandle::from_path`]
//! and walk the IR via the typed introspection methods.
//!
//! The deeply-recursive tail of the IR (`TypeDescriptor` /
//! `Expression` / `Statement` / `VmInstr`) rides as JSON strings — same
//! architectural trade-off the napi side makes (lifting every variant
//! into the host language's type system would mean tracking every
//! `compactc` op release in every binding generator).

use std::sync::Arc;

use moonproof_runtime_ir::{
    from_cbor_slice, from_path, ir::Native as RustNative, Argument as RustArgument,
    CircuitBody as RustCircuitBody, LedgerField as RustLedgerField, RuntimeIr,
    TypeDescriptor as RustTypeDescriptor, Witness as RustWitness,
};

use crate::error::RuntimeError;
use crate::types::CircuitId;

// =============================================================================
// Records mirroring RuntimeIr's named-entity surface.
// =============================================================================

/// Top-level metadata block from the IR header.
#[derive(Clone, uniffi::Record)]
pub struct ContractMetadata {
    pub schema_version: u32,
    pub compiler_version: String,
    pub language_version: String,
    pub runtime_version: String,
    pub circuit_count: u64,
    pub witness_count: u64,
    pub native_count: u64,
    pub ledger_field_count: u64,
    pub descriptor_count: u64,
    pub external_contract_count: u64,
    pub pure_circuit_count: u64,
}

/// One typed argument — name + JSON-encoded type descriptor.
#[derive(Clone, uniffi::Record)]
pub struct ArgumentSignature {
    pub name: String,
    pub type_json: String,
}

/// Signature for one provable / pure circuit.
#[derive(Clone, uniffi::Record)]
pub struct CircuitSignature {
    pub name: String,
    pub internal_name: String,
    pub exported: bool,
    pub pure: bool,
    pub proof: bool,
    pub arguments: Vec<ArgumentSignature>,
    pub result_type_json: String,
}

/// Signature for one witness. Witnesses are host-implemented — hosts
/// use this list to plan their [`crate::witnesses::Witnesses`]
/// callback's dispatch table.
#[derive(Clone, uniffi::Record)]
pub struct WitnessSignature {
    pub name: String,
    pub arguments: Vec<ArgumentSignature>,
    pub result_type_json: String,
}

/// Signature for one native — a host-symbol-bound function imported
/// from the Compact runtime (e.g. arithmetic primitives).
#[derive(Clone, uniffi::Record)]
pub struct NativeSignature {
    pub name: String,
    pub host_symbol: String,
    pub class: String,
    pub arguments: Vec<ArgumentSignature>,
    pub result_type_json: String,
}

/// One ledger schema entry.
#[derive(Clone, uniffi::Record)]
pub struct LedgerFieldInfo {
    pub name: String,
    pub exported: bool,
    pub index_json: String,
    pub storage_json: String,
}

/// Named type descriptor (one entry from the IR's `descriptors` map).
#[derive(Clone, uniffi::Record)]
pub struct DescriptorEntry {
    pub name: String,
    pub descriptor_json: String,
}

// =============================================================================
// RuntimeIrHandle Object.
// =============================================================================

/// Opaque parsed runtime-ir.cbor handle.
#[derive(uniffi::Object)]
pub struct RuntimeIrHandle {
    pub(crate) inner: Arc<RuntimeIr>,
}

#[uniffi::export]
impl RuntimeIrHandle {
    /// Parse a runtime-ir CBOR byte buffer.
    #[uniffi::constructor]
    pub fn from_cbor(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        bytes: Vec<u8>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let ir = from_cbor_slice(&bytes).map_err(|e| {
            RuntimeError::runtime(format!("RuntimeIrHandle.from_cbor: {e:?}"))
        })?;
        Ok(Arc::new(Self {
            inner: Arc::new(ir),
        }))
    }

    /// Parse a runtime-ir.cbor file from disk.
    #[uniffi::constructor]
    pub fn from_path(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        path: String,
    ) -> Result<Arc<Self>, RuntimeError> {
        let ir = from_path(&path).map_err(|e| {
            RuntimeError::runtime(format!("RuntimeIrHandle.from_path({path}): {e:?}"))
        })?;
        Ok(Arc::new(Self {
            inner: Arc::new(ir),
        }))
    }

    /// Top-level metadata block.
    pub fn contract_metadata(&self) -> ContractMetadata {
        let ir = &self.inner;
        ContractMetadata {
            schema_version: ir.schema_version,
            compiler_version: ir.compiler_version.clone(),
            language_version: ir.language_version.clone(),
            runtime_version: ir.runtime_version.clone(),
            circuit_count: ir.circuits.len() as u64,
            witness_count: ir.witnesses.len() as u64,
            native_count: ir.natives.len() as u64,
            ledger_field_count: ir.ledger.len() as u64,
            descriptor_count: ir.descriptors.len() as u64,
            external_contract_count: ir.external_contracts.len() as u64,
            pure_circuit_count: ir.pure_circuits.len() as u64,
        }
    }

    pub fn schema_version(&self) -> u32 {
        self.inner.schema_version
    }

    pub fn compiler_version(&self) -> String {
        self.inner.compiler_version.clone()
    }

    pub fn language_version(&self) -> String {
        self.inner.language_version.clone()
    }

    pub fn runtime_version(&self) -> String {
        self.inner.runtime_version.clone()
    }

    /// Names of every circuit declared in the IR.
    pub fn circuit_names(&self) -> Vec<String> {
        self.inner.circuits.iter().map(|c| c.name.clone()).collect()
    }

    /// Names of the IR's provable circuits (exported AND proof-bearing).
    pub fn provable_circuit_ids(&self) -> Vec<CircuitId> {
        self.inner
            .circuits
            .iter()
            .filter(|c| c.proof && c.exported)
            .map(|c| CircuitId {
                value: c.name.clone(),
            })
            .collect()
    }

    /// Names of every witness the contract may call.
    pub fn witness_names(&self) -> Vec<String> {
        self.inner
            .witnesses
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }

    /// Names of every ledger field declared in the IR (in declaration
    /// order — index N corresponds to field N).
    pub fn ledger_field_names(&self) -> Vec<String> {
        self.inner.ledger.iter().map(|f| f.name.clone()).collect()
    }

    /// Names of every native declared in the IR.
    pub fn native_names(&self) -> Vec<String> {
        self.inner.natives.iter().map(|n| n.name.clone()).collect()
    }

    /// Typed signatures of every circuit (provable + pure). Filter on
    /// `proof` / `pure` / `exported` to narrow.
    pub fn circuit_signatures(&self) -> Result<Vec<CircuitSignature>, RuntimeError> {
        self.inner.circuits.iter().map(circuit_to_ffi).collect()
    }

    /// Typed signatures of every witness.
    pub fn witness_signatures(&self) -> Result<Vec<WitnessSignature>, RuntimeError> {
        self.inner.witnesses.iter().map(witness_to_ffi).collect()
    }

    /// Signatures of every host-symbol-bound native function.
    pub fn native_signatures(&self) -> Result<Vec<NativeSignature>, RuntimeError> {
        self.inner.natives.iter().map(native_to_ffi).collect()
    }

    /// Ledger schema fields, one entry per top-level ledger declaration.
    pub fn ledger_fields(&self) -> Result<Vec<LedgerFieldInfo>, RuntimeError> {
        self.inner.ledger.iter().map(ledger_field_to_ffi).collect()
    }

    /// Named type descriptors from the IR's `descriptors` map. Order
    /// matches the IR's `IndexMap` insertion order.
    pub fn descriptor_entries(&self) -> Result<Vec<DescriptorEntry>, RuntimeError> {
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

    /// Look up a named descriptor by name.
    pub fn descriptor_by_name(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        name: String,
    ) -> Result<Option<String>, RuntimeError> {
        match self.inner.descriptors.get(&name) {
            None => Ok(None),
            Some(d) => Ok(Some(json(d, "descriptor_by_name")?)),
        }
    }

    /// JSON-encoded constructor block (arguments, initial-state, body).
    pub fn constructor_json(&self) -> Result<String, RuntimeError> {
        json(&self.inner.constructor, "constructor_json")
    }

    /// Argument signatures for the contract's constructor.
    pub fn constructor_arguments(&self) -> Result<Vec<ArgumentSignature>, RuntimeError> {
        self.inner
            .constructor
            .arguments
            .iter()
            .map(argument_to_ffi)
            .collect()
    }

    /// Re-emit the parsed IR back to a JSON string.
    pub fn to_json(&self) -> Result<String, RuntimeError> {
        serde_json::to_string(&*self.inner)
            .map_err(|e| RuntimeError::runtime(format!("RuntimeIrHandle.to_json: {e}")))
    }
}

// =============================================================================
// Free helpers — operate on JSON-encoded TypeDescriptor strings.
// =============================================================================

/// Top-level kind tag for a JSON-encoded `TypeDescriptor`. One of:
/// `"Boolean"`, `"Field"`, `"Uint"`, `"Bytes"`, `"Opaque"`, `"Vector"`,
/// `"Tuple"`, `"Struct"`, `"Enum"`, `"Alias"`, `"Contract"`, `"Cell"`,
/// `"Counter"`, `"Map"`, `"Set"`, `"List"`, `"MerkleTree"`,
/// `"HistoricMerkleTree"`.
#[uniffi::export]
pub fn type_descriptor_kind(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    type_json: String,
) -> Result<String, RuntimeError> {
    let descriptor: RustTypeDescriptor = serde_json::from_str(&type_json)
        .map_err(|e| RuntimeError::runtime(format!("type_descriptor_kind parse: {e}")))?;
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
    .to_owned())
}

/// Name field for descriptor variants that have one (`Struct`, `Enum`,
/// `Alias`, `Contract`, `Opaque`'s `tsType`). `None` for unnamed
/// kinds.
#[uniffi::export]
pub fn type_descriptor_name(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    type_json: String,
) -> Result<Option<String>, RuntimeError> {
    let descriptor: RustTypeDescriptor = serde_json::from_str(&type_json)
        .map_err(|e| RuntimeError::runtime(format!("type_descriptor_name parse: {e}")))?;
    Ok(match descriptor {
        RustTypeDescriptor::Struct { name, .. }
        | RustTypeDescriptor::Enum { name, .. }
        | RustTypeDescriptor::Alias { name, .. }
        | RustTypeDescriptor::Contract { name, .. } => Some(name),
        RustTypeDescriptor::Opaque { ts_type } => Some(ts_type),
        _ => None,
    })
}

// =============================================================================
// Conversion helpers.
// =============================================================================

fn json<T: serde::Serialize + ?Sized>(
    value: &T,
    context: &'static str,
) -> Result<String, RuntimeError> {
    serde_json::to_string(value)
        .map_err(|e| RuntimeError::runtime(format!("{context}: {e}")))
}

fn argument_to_ffi(arg: &RustArgument) -> Result<ArgumentSignature, RuntimeError> {
    Ok(ArgumentSignature {
        name: arg.name.clone(),
        type_json: json(&arg.arg_type, "ArgumentSignature.type_json")?,
    })
}

fn circuit_to_ffi(c: &RustCircuitBody) -> Result<CircuitSignature, RuntimeError> {
    let arguments: Vec<_> = c
        .arguments
        .iter()
        .map(argument_to_ffi)
        .collect::<Result<_, _>>()?;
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

fn witness_to_ffi(w: &RustWitness) -> Result<WitnessSignature, RuntimeError> {
    let arguments: Vec<_> = w
        .arguments
        .iter()
        .map(argument_to_ffi)
        .collect::<Result<_, _>>()?;
    Ok(WitnessSignature {
        name: w.name.clone(),
        arguments,
        result_type_json: json(&w.result_type, "WitnessSignature.result_type_json")?,
    })
}

fn native_to_ffi(n: &RustNative) -> Result<NativeSignature, RuntimeError> {
    let arguments: Vec<_> = n
        .arguments
        .iter()
        .map(argument_to_ffi)
        .collect::<Result<_, _>>()?;
    Ok(NativeSignature {
        name: n.name.clone(),
        host_symbol: n.host_symbol.clone(),
        class: n.class.clone(),
        arguments,
        result_type_json: json(&n.result_type, "NativeSignature.result_type_json")?,
    })
}

fn ledger_field_to_ffi(f: &RustLedgerField) -> Result<LedgerFieldInfo, RuntimeError> {
    Ok(LedgerFieldInfo {
        name: f.name.clone(),
        exported: f.exported,
        index_json: json(&f.index, "LedgerFieldInfo.index_json")?,
        storage_json: json(&f.storage, "LedgerFieldInfo.storage_json")?,
    })
}
