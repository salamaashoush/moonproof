//! Language-neutral binding model — the single place where structural
//! emit decisions are made.
//!
//! [`BindingModel`] pre-computes everything the facade emitters in
//! `moonproof-codegen` previously re-derived per language: nominal
//! type collection (deduped, children-before-parent, deterministic
//! order), circuit/constructor argument payload shapes, ledger field
//! kinds, and contract metadata (name case forms, embedded CBOR,
//! verifier-key digests, version strings). Printers consume the model
//! and supply syntax only; leaf type spellings come from the
//! `[host.<lang>]` tables in `data/types.toml`.
//!
//! Type shapes stay as borrowed [`TypeDescriptor`]s — the descriptor
//! is already a stable, behavior-free data model; re-encoding it
//! would only add a drift surface.

use std::collections::BTreeSet;

use moonproof_runtime_ir::ir::{Argument, LedgerField, Storage, TypeDescriptor, Witness};

use crate::error::Result;
use crate::ir::TypedContractIR;

/// Everything a facade printer needs, pre-decided.
pub struct BindingModel<'a> {
    pub meta: ContractMeta,
    /// Nominal types (`Struct` / `Enum` descriptors) in emit order:
    /// deduped by name, children before parents, IR declaration order
    /// otherwise. `Alias` is transparent — every emitter renders the
    /// aliased shape under the alias name at use sites only.
    pub nominals: Vec<&'a TypeDescriptor>,
    /// Curve-point host types (`JubjubPoint`, `Secp256r1Point`, …) the
    /// contract's types reference, sorted. Unlike nominals they are not
    /// generated: each is a record of the moonproof runtime module, so
    /// a printer whose language needs it imports exactly these.
    pub curve_points: Vec<&'static str>,
    /// Exported provable circuits, in IR order.
    pub circuits: Vec<CircuitModel<'a>>,
    pub constructor: ConstructorModel<'a>,
    pub witnesses: &'a [Witness],
    pub ledger: &'a [LedgerField],
}

pub struct ContractMeta {
    /// Raw contract name as compactc knows it (`counter`).
    pub name: String,
    /// `PascalCase` form (`Counter`).
    pub pascal: String,
    /// The full `runtime-ir.cbor`, base64-encoded for embedding.
    pub cbor_base64: String,
    /// Raw CBOR bytes (for emitters that ship a side file).
    pub cbor: Vec<u8>,
    /// `(circuit name, sha256 hex)` pairs, manifest order.
    pub verifier_key_digests: Vec<(String, String)>,
    /// Names of exported provable circuits, IR order.
    pub provable_circuits: Vec<String>,
    pub compiler_version: String,
    pub language_version: String,
    pub runtime_version: String,
    pub schema_version: u32,
}

pub struct CircuitModel<'a> {
    pub name: &'a str,
    pub arguments: &'a [Argument],
    pub result_type: &'a TypeDescriptor,
    /// How the typed arguments lower into the single `RuntimeValue`
    /// args payload of `execute_circuit`.
    pub payload: PayloadShape<'a>,
}

pub struct ConstructorModel<'a> {
    pub arguments: &'a [Argument],
    pub payload: PayloadShape<'a>,
}

/// Shape of the `RuntimeValue` argument payload.
pub enum PayloadShape<'a> {
    /// No declared arguments — pass the language's `RuntimeValue` null.
    Null,
    /// Exactly one argument — pass it bare.
    Single(&'a str),
    /// Two or more — wrap in a `RuntimeValue` array, this order.
    Array(Vec<&'a str>),
}

impl<'a> BindingModel<'a> {
    pub fn build(typed: &'a TypedContractIR) -> Result<Self> {
        let ir = typed.runtime_ir.as_ref();

        let cbor = moonproof_runtime_ir::to_cbor_vec(ir);
        let cbor_base64 = base64_encode(&cbor);

        let provable_circuits: Vec<String> = ir
            .circuits
            .iter()
            .filter(|c| c.exported && c.proof)
            .map(|c| c.name.clone())
            .collect();

        let verifier_key_digests = typed
            .manifest
            .verifier_keys
            .iter()
            .map(|(k, e)| (k.clone(), e.sha256.clone()))
            .collect();

        let meta = ContractMeta {
            name: typed.contract_name.clone(),
            pascal: pascal_case(&typed.contract_name),
            cbor_base64,
            cbor,
            verifier_key_digests,
            provable_circuits,
            compiler_version: ir.compiler_version.clone(),
            language_version: ir.language_version.clone(),
            runtime_version: ir.runtime_version.clone(),
            schema_version: ir.schema_version,
        };

        // Collect only nominal types actually reachable from the contract's
        // public API (constructor, exported provable circuits, witnesses, and
        // exported ledger fields) — omitting unused stdlib descriptors and
        // private internal helper circuits so every target language stays
        // concise and free of dead boilerplate.
        let mut seen = BTreeSet::new();
        let mut nominals = Vec::new();
        for a in &ir.constructor.arguments {
            collect_nominals(&a.arg_type, &mut seen, &mut nominals);
        }
        for c in ir.circuits.iter().filter(|c| c.exported && c.proof) {
            for a in &c.arguments {
                collect_nominals(&a.arg_type, &mut seen, &mut nominals);
            }
            collect_nominals(&c.result_type, &mut seen, &mut nominals);
        }
        for w in &ir.witnesses {
            for a in &w.arguments {
                collect_nominals(&a.arg_type, &mut seen, &mut nominals);
            }
            collect_nominals(&w.result_type, &mut seen, &mut nominals);
        }
        for f in ir.ledger.iter().filter(|f| f.exported) {
            collect_storage_nominals(&f.storage, &mut seen, &mut nominals);
        }

        let mut curve_points = BTreeSet::new();
        for a in &ir.constructor.arguments {
            collect_curve_points(&a.arg_type, &mut curve_points);
        }
        for c in ir.circuits.iter().filter(|c| c.exported && c.proof) {
            for a in &c.arguments {
                collect_curve_points(&a.arg_type, &mut curve_points);
            }
            collect_curve_points(&c.result_type, &mut curve_points);
        }
        for w in &ir.witnesses {
            for a in &w.arguments {
                collect_curve_points(&a.arg_type, &mut curve_points);
            }
            collect_curve_points(&w.result_type, &mut curve_points);
        }
        for f in ir.ledger.iter().filter(|f| f.exported) {
            collect_storage_curve_points(&f.storage, &mut curve_points);
        }

        let circuits = ir
            .circuits
            .iter()
            .filter(|c| c.exported && c.proof)
            .map(|c| CircuitModel {
                name: &c.name,
                arguments: &c.arguments,
                result_type: &c.result_type,
                payload: payload_shape(&c.arguments),
            })
            .collect();

        let constructor = ConstructorModel {
            arguments: &ir.constructor.arguments,
            payload: payload_shape(&ir.constructor.arguments),
        };

        Ok(Self {
            meta,
            nominals,
            curve_points: curve_points.into_iter().collect(),
            circuits,
            constructor,
            witnesses: &ir.witnesses,
            ledger: &ir.ledger,
        })
    }

    /// Exported ledger fields paired with their true on-chain slot index
    /// in `runtime_ir.ledger`. Private module fields (such as imported
    /// modules' internal `_isInitialized` slots) are omitted while keeping
    /// the exact slot indices intact for state reads.
    #[must_use]
    pub fn exported_ledger(&self) -> Vec<(usize, &'a LedgerField)> {
        self.ledger
            .iter()
            .enumerate()
            .filter(|(_, f)| f.exported)
            .collect()
    }

    /// Nominal types (`Struct` / `Enum`) actually reachable from the
    /// contract's public API: constructor arguments, exported provable
    /// circuits (arguments + results), and exported ledger fields.
    ///
    /// Omits internal/unexported helper types (such as Compact stdlib
    /// internal structs only referenced inside private helper circuits),
    /// keeping generated bindings concise and free of dead types.
    #[must_use]
    pub fn public_nominals(&self) -> Vec<&'a TypeDescriptor> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for a in self.constructor.arguments {
            collect_nominals(&a.arg_type, &mut seen, &mut out);
        }
        for c in &self.circuits {
            for a in c.arguments {
                collect_nominals(&a.arg_type, &mut seen, &mut out);
            }
            collect_nominals(c.result_type, &mut seen, &mut out);
        }
        for (_, f) in self.exported_ledger() {
            collect_storage_nominals(&f.storage, &mut seen, &mut out);
        }
        out
    }
}

fn collect_storage_nominals<'a>(
    storage: &'a Storage,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<&'a TypeDescriptor>,
) {
    match storage {
        Storage::Counter => {}
        Storage::Cell { of }
        | Storage::Set { of }
        | Storage::List { of }
        | Storage::MerkleTree { of }
        | Storage::HistoricMerkleTree { of } => collect_nominals(of, seen, out),
        Storage::Map { key, value } => {
            collect_nominals(key, seen, out);
            collect_nominals(value, seen, out);
        }
    }
}

fn collect_storage_curve_points(storage: &Storage, out: &mut BTreeSet<&'static str>) {
    match storage {
        Storage::Counter => {}
        Storage::Cell { of }
        | Storage::Set { of }
        | Storage::List { of }
        | Storage::MerkleTree { of }
        | Storage::HistoricMerkleTree { of } => collect_curve_points(of, out),
        Storage::Map { key, value } => {
            collect_curve_points(key, out);
            collect_curve_points(value, out);
        }
    }
}

fn payload_shape(args: &[Argument]) -> PayloadShape<'_> {
    match args {
        [] => PayloadShape::Null,
        [one] => PayloadShape::Single(&one.name),
        many => PayloadShape::Array(many.iter().map(|a| a.name.as_str()).collect()),
    }
}

fn collect_nominals<'a>(
    d: &'a TypeDescriptor,
    seen: &mut BTreeSet<String>,
    out: &mut Vec<&'a TypeDescriptor>,
) {
    match d {
        TypeDescriptor::Struct { name, elements } => {
            if !seen.insert(name.clone()) {
                return;
            }
            for f in elements {
                collect_nominals(&f.field_type, seen, out);
            }
            out.push(d);
        }
        TypeDescriptor::Enum { name, .. } => {
            if !seen.insert(name.clone()) {
                return;
            }
            out.push(d);
        }
        TypeDescriptor::Alias { of, .. }
        | TypeDescriptor::Cell { of }
        | TypeDescriptor::Set { of }
        | TypeDescriptor::List { of }
        | TypeDescriptor::MerkleTree { of, .. }
        | TypeDescriptor::HistoricMerkleTree { of, .. } => collect_nominals(of, seen, out),
        TypeDescriptor::Vector { elt_type, .. } => collect_nominals(elt_type, seen, out),
        TypeDescriptor::Tuple { types } => {
            for t in types {
                collect_nominals(t, seen, out);
            }
        }
        TypeDescriptor::Map { key, value } => {
            collect_nominals(key, seen, out);
            collect_nominals(value, seen, out);
        }
        _ => {}
    }
}

fn collect_curve_points(d: &TypeDescriptor, out: &mut BTreeSet<&'static str>) {
    match d {
        TypeDescriptor::JubjubPoint => {
            out.insert("JubjubPoint");
        }
        TypeDescriptor::Opaque { ts_type } if ts_type == "JubjubPoint" => {
            collect_curve_points(&TypeDescriptor::JubjubPoint, out);
        }
        TypeDescriptor::Secp256k1Point => {
            out.insert("Secp256k1Point");
        }
        TypeDescriptor::Secp256r1Point => {
            out.insert("Secp256r1Point");
        }
        TypeDescriptor::Curve25519Point => {
            out.insert("Curve25519Point");
        }
        TypeDescriptor::Struct { elements, .. } => {
            for f in elements {
                collect_curve_points(&f.field_type, out);
            }
        }
        TypeDescriptor::Alias { of, .. }
        | TypeDescriptor::Cell { of }
        | TypeDescriptor::Set { of }
        | TypeDescriptor::List { of }
        | TypeDescriptor::MerkleTree { of, .. }
        | TypeDescriptor::HistoricMerkleTree { of, .. } => collect_curve_points(of, out),
        TypeDescriptor::Vector { elt_type, .. } => collect_curve_points(elt_type, out),
        TypeDescriptor::Tuple { types } => {
            for t in types {
                collect_curve_points(t, out);
            }
        }
        TypeDescriptor::Map { key, value } => {
            collect_curve_points(key, out);
            collect_curve_points(value, out);
        }
        _ => {}
    }
}

/// Identical semantics to `moonproof_codegen::pascal_case` — the
/// emitters' historical casing.
pub fn pascal_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut up = true;
    for ch in s.chars() {
        if ch == '_' || ch == '-' || ch.is_whitespace() {
            up = true;
        } else if up {
            out.extend(ch.to_uppercase());
            up = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
