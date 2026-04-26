//! Typed introspection over a parsed `runtime-ir.json`.
//!
//! Per RFC 0001's coverage clause — *"hosts can introspect a
//! contract's signatures, ledger schema, witness signatures
//! programmatically without re-parsing the JSON"* — this module adds
//! the inspection methods on [`crate::runtime_entry_points::RuntimeIrHandle`]
//! that surface every top-level construct from
//! [`moonproof_runtime_ir::RuntimeIr`] as plain Records.
//!
//! ## Why deep IR fields ride as JSON strings
//!
//! [`moonproof_runtime_ir::TypeDescriptor`], [`Expression`],
//! [`Statement`], and [`VmInstr`] are deeply-recursive enums (each
//! variant carries `Box<Self>` recursively, with up to ~30 variants
//! per level). UniFFI's enum bindgen lifts every reachable variant
//! into the host language's type system, which in practice means
//! every binding has to model the entire enum tree — a moving target
//! every time a `compactc` release adds an op. The architectural
//! trade-off: surface the *shape* of every named entity (circuits,
//! witnesses, ledger fields, descriptors) typed, but keep the
//! recursive tail (TypeDescriptor / Expression / Statement / VmInstr)
//! as JSON strings so hosts that *do* need deep inspection re-parse
//! natively. This matches RFC 0001 §"Modular: surface every public
//! type" — every named construct *is* surfaced; the tail's structural
//! fidelity is on the host's terms.
//!
//! Helper free functions ([`type_descriptor_kind`] /
//! [`type_descriptor_name`]) cover the two most common introspection
//! questions ("what kind of type is this?", "is it a named type?")
//! without forcing every host to write a JSON parser.

use std::sync::Arc;

use moonproof_runtime_ir::ir::Native as RustNative;
use moonproof_runtime_ir::{
    Argument as RustArgument, CircuitBody as RustCircuitBody, LedgerField as RustLedgerField,
    TypeDescriptor as RustTypeDescriptor, Witness as RustWitness,
};

use crate::runtime_entry_points::RuntimeIrHandle;
use crate::runtime_providers::RuntimeError;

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

/// Signature for one provable / pure circuit. `body_json` is the full
/// `Statement` IR as JSON; hosts that just want to know the call shape
/// can ignore it.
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

/// Signature for one witness. Witnesses are host-implemented; hosts
/// use this list to build their dispatch table.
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

/// One ledger schema entry — `index_json` is the index expression as
/// JSON; `storage_json` is the storage descriptor as JSON.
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
// Conversion helpers.
// =============================================================================

fn json<T: serde::Serialize + ?Sized>(
    value: &T,
    context: &'static str,
) -> Result<String, RuntimeError> {
    serde_json::to_string(value).map_err(|e| RuntimeError::Runtime {
        details: format!("{context}: {e}"),
    })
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

// =============================================================================
// RuntimeIrHandle introspection methods.
// =============================================================================

#[uniffi::export]
impl RuntimeIrHandle {
    /// Top-level metadata block.
    pub fn contract_metadata(&self) -> ContractMetadata {
        let ir = self.ir();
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

    /// Signatures of every circuit (provable + pure). Filter on
    /// `proof` / `pure` / `exported` to narrow.
    pub fn circuit_signatures(&self) -> Result<Vec<CircuitSignature>, RuntimeError> {
        self.ir().circuits.iter().map(circuit_to_ffi).collect()
    }

    /// Signatures of every witness. Hosts use this list to plan their
    /// [`crate::runtime_entry_points::Witnesses`] callback's dispatch
    /// table.
    pub fn witness_signatures(&self) -> Result<Vec<WitnessSignature>, RuntimeError> {
        self.ir().witnesses.iter().map(witness_to_ffi).collect()
    }

    /// Signatures of every host-symbol-bound native function the IR
    /// imports.
    pub fn native_signatures(&self) -> Result<Vec<NativeSignature>, RuntimeError> {
        self.ir().natives.iter().map(native_to_ffi).collect()
    }

    /// Ledger schema fields, one entry per top-level ledger declaration.
    pub fn ledger_fields(&self) -> Result<Vec<LedgerFieldInfo>, RuntimeError> {
        self.ir()
            .ledger
            .iter()
            .map(ledger_field_to_ffi)
            .collect()
    }

    /// Named type descriptors from the IR's `descriptors` map. Order
    /// matches the IR's [`indexmap::IndexMap`] insertion order.
    pub fn descriptor_entries(&self) -> Result<Vec<DescriptorEntry>, RuntimeError> {
        self.ir()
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

    /// Look up a named descriptor by name; returns `None` if the
    /// name isn't in the IR's `descriptors` map.
    pub fn descriptor_by_name(&self, name: String) -> Result<Option<String>, RuntimeError> {
        let ir = self.ir();
        match ir.descriptors.get(&name) {
            None => Ok(None),
            Some(d) => Ok(Some(json(d, "descriptor_by_name")?)),
        }
    }

    /// JSON-encoded constructor block (arguments, initial-state, body).
    /// Useful for hosts that want to inspect or render the constructor
    /// without re-parsing the full IR.
    pub fn constructor_json(&self) -> Result<String, RuntimeError> {
        json(&self.ir().constructor, "constructor_json")
    }

    /// Argument signatures for the contract's constructor.
    pub fn constructor_arguments(&self) -> Result<Vec<ArgumentSignature>, RuntimeError> {
        self.ir()
            .constructor
            .arguments
            .iter()
            .map(argument_to_ffi)
            .collect()
    }
}

// =============================================================================
// TypeDescriptor introspection helpers — operate on JSON strings.
// =============================================================================

/// Top-level kind tag for a JSON-encoded `TypeDescriptor`. One of:
/// `"Boolean"`, `"Field"`, `"Uint"`, `"Bytes"`, `"Opaque"`, `"Vector"`,
/// `"Tuple"`, `"Struct"`, `"Enum"`, `"Alias"`, `"Contract"`, `"Cell"`,
/// `"Counter"`, `"Map"`, `"Set"`, `"List"`, `"MerkleTree"`,
/// `"HistoricMerkleTree"`. Matches the variant names of
/// [`moonproof_runtime_ir::TypeDescriptor`] verbatim. Returns
/// `RuntimeError::Runtime` if `json` doesn't parse as a TypeDescriptor.
#[uniffi::export]
pub fn type_descriptor_kind(json: String) -> Result<String, RuntimeError> {
    let td: RustTypeDescriptor =
        serde_json::from_str(&json).map_err(|e| RuntimeError::Runtime {
            details: format!("type_descriptor_kind: parse: {e}"),
        })?;
    Ok(match td {
        RustTypeDescriptor::Boolean => "Boolean",
        RustTypeDescriptor::Field => "Field",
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
    }
    .to_owned())
}

/// Name field for descriptor variants that have one (`Struct`, `Enum`,
/// `Alias`, `Contract`, `Opaque`'s `tsType`). `None` for unnamed
/// kinds (`Boolean`, `Field`, `Uint`, etc.). Returns
/// `RuntimeError::Runtime` if `json` doesn't parse.
#[uniffi::export]
pub fn type_descriptor_name(json: String) -> Result<Option<String>, RuntimeError> {
    let td: RustTypeDescriptor =
        serde_json::from_str(&json).map_err(|e| RuntimeError::Runtime {
            details: format!("type_descriptor_name: parse: {e}"),
        })?;
    Ok(match td {
        RustTypeDescriptor::Struct { name, .. }
        | RustTypeDescriptor::Enum { name, .. }
        | RustTypeDescriptor::Alias { name, .. }
        | RustTypeDescriptor::Contract { name, .. } => Some(name),
        RustTypeDescriptor::Opaque { ts_type } => Some(ts_type),
        _ => None,
    })
}

// =============================================================================
// pub(crate) accessor on the existing RuntimeIrHandle.
// =============================================================================

impl RuntimeIrHandle {
    /// Borrow the underlying parsed IR. Crate-private so the
    /// [`crate::runtime_entry_points`] module's existing methods don't
    /// have to expose their internals.
    fn ir(&self) -> Arc<moonproof_runtime_ir::RuntimeIr> {
        self.inner_ir()
    }
}
