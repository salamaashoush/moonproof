//! In-process Python emitter — turns a [`TypedContractIR`] into a
//! single `<name>.py` source file.
//!
//! Generated code depends ONLY on `moonproof-ffi` (the `UniFFI`
//! bindgen output of `crates/ffi`).
//! Lifecycle (deploy / call / find / submit) lives in the SDK module
//! and is invoked by the user against the codegen-emitted contract
//! class's `runtime_ir_cbor_bytes` + `witnesses_callback`.
//!
//! The emitted module exports a single per-contract class named
//! `<Cap>` (`PascalCase` of the contract name — `counter` → `Counter`,
//! `identity_registry` → `IdentityRegistry`). All metadata
//! (`CONTRACT_NAME`, `PROVABLE_CIRCUITS`, `VERIFIER_KEY_DIGESTS`,
//! `RUNTIME_IR_CBOR_BASE64`) lives as class attributes on `<Cap>` so
//! multiple contracts in the same project import without collision.
//! `<Cap>Args` and `<Cap>Ledger` carry the contract name as a prefix
//! for the same reason.

use std::fmt::Write as _;

use moonproof_codegen_core::{
    is_ascii_ident, to_pascal, to_snake, BindingModel, CircuitModel, PayloadShape, TypedContractIR,
};

fn escape_py_keyword(ident: &str) -> String {
    const PY_KEYWORDS: &[&str] = &[
        "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
        "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global",
        "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
        "try", "while", "with", "yield",
    ];
    if PY_KEYWORDS.contains(&ident) {
        format!("{ident}_")
    } else {
        ident.to_owned()
    }
}

fn py_stem(raw: &str) -> String {
    if is_ascii_ident(raw) {
        raw.to_owned()
    } else {
        to_snake(raw)
    }
}

fn py_ident(raw: &str) -> String {
    escape_py_keyword(&py_stem(raw))
}

fn py_param(raw: &str) -> String {
    let id = py_ident(raw);
    if matches!(id.as_str(), "self" | "ctx") {
        format!("{id}_")
    } else {
        id
    }
}

pub(crate) fn py_member_key(raw: &str) -> String {
    let base = to_snake(raw);
    if base == "_" {
        return base;
    }
    escape_py_keyword(&base)
}

pub(crate) fn py_param_key(raw: &str) -> String {
    let id = py_member_key(raw);
    if matches!(id.as_str(), "self" | "ctx") {
        format!("{id}_")
    } else {
        id
    }
}

pub(crate) fn py_type(raw: &str) -> String {
    let base = if is_ascii_ident(raw) {
        raw.to_owned()
    } else {
        to_pascal(raw)
    };
    if base == "_" {
        return base;
    }
    escape_py_keyword(&base)
}

fn py_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The single `RuntimeValue` an argument list lowers into.
///
/// Python's host types are dynamic, so the generic `_to_runtime_value`
/// coercion emitted at the top of the module does the work — including
/// the dataclass branch that reaches generated struct types. There is
/// no per-descriptor rendering to do beyond routing every argument
/// through it, which is what an emit that passed the bare value was
/// missing.
fn payload_py(payload: &PayloadShape<'_>, prefix: &str) -> String {
    let arg_ref = |n: &str| {
        if prefix.is_empty() {
            py_param(n)
        } else {
            format!("{prefix}{}", py_ident(n))
        }
    };
    match payload {
        PayloadShape::Null => "RuntimeValue.NULL()".to_owned(),
        PayloadShape::Single(n) => format!("to_runtime_value({})", arg_ref(n)),
        PayloadShape::Array(names) => {
            let items: Vec<String> = names
                .iter()
                .map(|n| format!("to_runtime_value({})", arg_ref(n)))
                .collect();
            format!("RuntimeValue.ARRAY(items=[{}])", items.join(", "))
        }
    }
}
use moonproof_runtime_ir::ir::{Storage, TypeDescriptor};

use crate::{EmittedContract, RenderError};

const LANG: &str = "python";

pub fn emit(typed: &TypedContractIR) -> crate::Result<EmittedContract> {
    let model = BindingModel::build(typed).map_err(|e| RenderError::new(LANG, e.to_string()))?;
    let name = &model.meta.name;
    let cap = py_type(&model.meta.pascal);

    let mut s = String::new();

    write_preamble(&mut s, &model)?;

    // ----- nominal type emit (struct/enum/alias) -----
    let mut decls = String::new();
    for desc in &model.nominals {
        render_nominal(desc, &mut decls);
    }
    if !decls.is_empty() {
        s.push_str(&decls);
        s.push('\n');
    }

    write_args_class(&mut s, &model, &cap)?;
    write_ledger_class(&mut s, &model, &cap)?;
    write_handle_class(&mut s, &model, &cap)?;
    write_contract_class(&mut s, &model, name, &cap)?;

    // ----- _<Cap>Circuits dispatcher (private — accessed via Contract.circuits) -----
    writeln!(s, "class _{cap}Circuits:").map_err(render_err)?;
    writeln!(
        s,
        "    def __init__(self, executable: IrExecutable) -> None:\n        \
             self._executable = executable\n"
    )
    .map_err(render_err)?;

    for c in &model.circuits {
        emit_circuit_dispatcher(&mut s, c)?;
    }
    writeln!(s).map_err(render_err)?;

    Ok(EmittedContract {
        source: s,
        source_filename: format!("{name}.py"),
        runtime_ir_cbor: Vec::new(),
        runtime_ir_filename: format!("{name}.runtime-ir.cbor"),
    })
}

fn write_preamble(s: &mut String, model: &BindingModel<'_>) -> Result<(), RenderError> {
    // ----- header -----
    writeln!(
        s,
        "# AUTO-GENERATED by moonproof-codegen v{ver} from\n\
         #   compactc:  {cv}\n\
         #   language:  {lv}\n\
         #   runtime:   {rv}\n\
         #   schema:    v{sv}\n\
         # Do not edit by hand. Re-run `moonproof codegen --lang python`\n\
         # after compactc.",
        ver = env!("CARGO_PKG_VERSION"),
        cv = model.meta.compiler_version,
        lv = model.meta.language_version,
        rv = model.meta.runtime_version,
        sv = model.meta.schema_version,
    )
    .map_err(render_err)?;
    writeln!(s).map_err(render_err)?;

    // ----- imports -----
    let mut runtime_imports = vec![
        "Account",
        "Chain",
        "CircuitContext",
        "CircuitResults",
        "ConstructorContext",
        "ConstructorResult",
        "Contract",
        "ContractHandle",
        "ContractStateHandle",
        "HistoricMerkleTreeSnapshot",
        "IrExecutable",
        "MapEntry",
        "MerkleTreeSnapshot",
        "Receipt",
        "RuntimeValue",
        "Witnesses",
        "run_circuit",
        "run_initialize",
        "to_runtime_value",
    ];
    runtime_imports.extend(model.curve_points.iter().copied());
    runtime_imports.sort_unstable();
    let runtime_imports = runtime_imports.iter().fold(String::new(), |mut out, n| {
        let _ = writeln!(out, "    {n},");
        out
    });
    writeln!(
        s,
        "from __future__ import annotations\n\
         \n\
         import base64\n\
         from dataclasses import dataclass\n\
         from typing import Any, List, Optional, Union\n\
         \n\
         from moonproof import (\n\
         {runtime_imports}\
         )\n"
    )
    .map_err(render_err)
}

fn write_args_class(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    // ----- <Cap>Args dataclass (prefixed so multi-contract imports don't collide) -----
    if model.constructor.arguments.is_empty() {
        writeln!(s, "@dataclass\nclass {cap}Args:\n    pass\n").map_err(render_err)?;
    } else {
        writeln!(s, "@dataclass\nclass {cap}Args:").map_err(render_err)?;
        for a in model.constructor.arguments {
            writeln!(
                s,
                "    {}: {}",
                py_ident(&a.name),
                descriptor_py(&a.arg_type)
            )
            .map_err(render_err)?;
        }
        writeln!(s).map_err(render_err)?;
    }
    Ok(())
}

fn write_ledger_class(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    // ----- <Cap>Ledger dataclass -----
    let exported = model.exported_ledger();
    writeln!(s, "@dataclass\nclass {cap}Ledger:").map_err(render_err)?;
    if exported.is_empty() {
        writeln!(s, "    pass\n").map_err(render_err)?;
    } else {
        for (_, f) in exported {
            let ty = ledger_field_py(&f.storage);
            writeln!(s, "    {}: {ty}", py_ident(&f.name)).map_err(render_err)?;
        }
        writeln!(s).map_err(render_err)?;
    }
    Ok(())
}

fn write_contract_class(
    s: &mut String,
    model: &BindingModel<'_>,
    name: &str,
    cap: &str,
) -> Result<(), RenderError> {
    let cbor_b64 = &model.meta.cbor_base64;
    let name_lit = py_str(name);
    // ----- <Cap> contract class -----
    let provable_list = model
        .meta
        .provable_circuits
        .iter()
        .map(|n| py_str(n))
        .collect::<Vec<_>>()
        .join(", ");

    writeln!(
        s,
        "class {cap}:\n    \
             \"\"\"Pure-compute contract surface emitted from runtime-ir.cbor.\n    \
             \n    \
             Construct with a host-supplied :class:`Witnesses` callback. The\n    \
             ``runtime_ir_cbor_bytes`` + ``witnesses_callback`` attributes are\n    \
             load-bearing — host lifecycle helpers (``moonproof.compile_contract``)\n    \
             read them structurally.\n    \
             \"\"\"\n    \
             # ----- per-contract metadata (class statics — disambiguates when\n    \
             # multiple contracts are imported into the same module). -----\n    \
             CONTRACT_NAME: str = {name_lit}\n    \
             PROVABLE_CIRCUITS: tuple[str, ...] = ({provable_list},)"
    )
    .map_err(render_err)?;
    writeln!(s, "    VERIFIER_KEY_DIGESTS: dict[str, str] = {{").map_err(render_err)?;
    for (k, v) in &model.meta.verifier_key_digests {
        writeln!(s, "        {}: {},", py_str(k), py_str(v)).map_err(render_err)?;
    }
    writeln!(s, "    }}").map_err(render_err)?;
    writeln!(
        s,
        "    # runtime-ir.cbor bytes, base64-encoded. Decoded once per\n    \
             # construction so the host doesn't pay the parse on every call.\n    \
             RUNTIME_IR_CBOR_BASE64: str = \"{cbor_b64}\"\n"
    )
    .map_err(render_err)?;

    writeln!(
        s,
        "    def __init__(self, witnesses: Witnesses) -> None:\n        \
             self.witnesses_callback: Witnesses = witnesses\n        \
             self.runtime_ir_cbor_bytes: bytes = base64.b64decode(self.RUNTIME_IR_CBOR_BASE64)\n        \
             self._executable: IrExecutable = IrExecutable.from_cbor_slice(\n            \
                 self.runtime_ir_cbor_bytes, witnesses\n        \
             )\n        \
             self._ledger_schemas = self._executable.ledger_schemas()\n        \
             self.circuits: _{cap}Circuits = _{cap}Circuits(self._executable)\n        \
             self.impure_circuits: _{cap}Circuits = self.circuits\n        \
             self.provable_circuits: _{cap}Circuits = self.circuits\n"
    )
    .map_err(render_err)?;

    // initial_state
    let ctor_args_decl = if model.constructor.arguments.is_empty() {
        String::new()
    } else {
        format!(", args: {cap}Args")
    };
    let ctor_args_payload = payload_py(&model.constructor.payload, "args.");
    writeln!(
        s,
        "    async def initial_state(\n        \
                 self, ctx: ConstructorContext{ctor_args_decl}\n    \
             ) -> ConstructorResult:\n        \
                 return await run_initialize(self._executable, ctx, {ctor_args_payload})\n"
    )
    .map_err(render_err)?;

    // ledger() method on Contract — closes over self._executable so
    // every read uses the parsed-once schemas.
    writeln!(
        s,
        "    def ledger(self, state: Union[bytes, ContractStateHandle]) -> {cap}Ledger:\n        \
             handle = state if isinstance(state, ContractStateHandle) else \
ContractStateHandle.from_bytes_with_schemas(state, self._ledger_schemas)"
    )
    .map_err(render_err)?;
    let exported = model.exported_ledger();
    if exported.is_empty() {
        writeln!(s, "        return {cap}Ledger()\n").map_err(render_err)?;
    } else {
        writeln!(s, "        return {cap}Ledger(").map_err(render_err)?;
        for (idx, f) in exported {
            emit_ledger_field_reader(s, idx, f)?;
        }
        writeln!(s, "        )\n").map_err(render_err)?;
    }

    write_contract_chain_methods(s, cap)
}

fn write_contract_chain_methods(s: &mut String, cap: &str) -> Result<(), RenderError> {
    writeln!(
        s,
        "    @classmethod\n    \
             def deploy(\n        \
                 cls,\n        \
                 chain: Chain,\n        \
                 *,\n        \
                 as_: Optional[Union[str, Account]] = None,\n        \
                 args: Any = None,\n        \
                 private_state: Any = None,\n        \
                 witnesses: Optional[Witnesses] = None,\n    \
             ) -> {cap}Handle:\n        \
                 \"\"\"Deploy this contract on ``chain`` and return a typed handle.\"\"\"\n        \
                 return {cap}Handle(\n            \
                     chain.deploy(\n                \
                         cls.CONTRACT_NAME,\n                \
                         as_=as_,\n                \
                         args=args,\n                \
                         private_state=private_state,\n                \
                         witnesses=witnesses,\n            \
                     )\n        \
                 )\n\n    \
             @classmethod\n    \
             def join(\n        \
                 cls,\n        \
                 chain: Chain,\n        \
                 address: str,\n        \
                 *,\n        \
                 private_state: Any = None,\n        \
                 witnesses: Optional[Witnesses] = None,\n    \
             ) -> {cap}Handle:\n        \
                 \"\"\"Attach to an already-deployed instance on ``chain``.\"\"\"\n        \
                 return {cap}Handle(\n            \
                     chain.join(\n                \
                         cls.CONTRACT_NAME,\n                \
                         address,\n                \
                         private_state=private_state,\n                \
                         witnesses=witnesses,\n            \
                     )\n        \
                 )\n"
    )
    .map_err(render_err)
}

fn write_handle_class(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    writeln!(
        s,
        "class {cap}Handle(ContractHandle):\n    \
             \"\"\"Typed handle to a deployed or joined ``{cap}`` contract on a :class:`Chain`.\"\"\"\n\n    \
             def as_(self, account: Union[str, Account]) -> {cap}Handle:\n        \
                 return {cap}Handle(self._contract.as_(account))\n\n    \
             def as_account(self, account: Union[str, Account]) -> {cap}Handle:\n        \
                 return self.as_(account)\n"
    )
    .map_err(render_err)?;

    for c in &model.circuits {
        let args_decl = if c.arguments.is_empty() {
            String::new()
        } else {
            let parts: Vec<String> = c
                .arguments
                .iter()
                .map(|a| format!("{}: {}", py_param(&a.name), descriptor_py(&a.arg_type)))
                .collect();
            format!(", {}", parts.join(", "))
        };
        let call_args = if c.arguments.is_empty() {
            String::new()
        } else {
            let parts: Vec<String> = c
                .arguments
                .iter()
                .map(|a| format!("to_runtime_value({})", py_param(&a.name)))
                .collect();
            format!(", {}", parts.join(", "))
        };
        let method = py_ident(c.name);
        let stem = py_stem(c.name);
        let raw_lit = py_str(c.name);
        let (ret_ann, call_stmt) = py_return_annotation_and_call(c.name, c.result_type, &call_args);
        writeln!(
            s,
            "    def {method}(self{args_decl}) -> {ret_ann}:\n        \
                 {call_stmt}\n\n    \
             def {stem}_tx(self{args_decl}) -> Receipt:\n        \
                 return self._contract.tx({raw_lit}{call_args})\n\n    \
             def prove_{stem}(self{args_decl}) -> bytes:\n        \
                 return self._contract.prove({raw_lit}{call_args})\n",
        )
        .map_err(render_err)?;
    }

    for (_, f) in model.exported_ledger() {
        let stem = py_stem(&f.name);
        let raw_lit = py_str(&f.name);
        match &f.storage {
            Storage::Counter => {
                writeln!(
                    s,
                    "    def read_{stem}(self) -> int:\n        \
                         return int(self._contract.read({raw_lit}))\n",
                )
                .map_err(render_err)?;
            }
            Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. } => {
                writeln!(
                    s,
                    "    def read_{stem}(self) -> Any:\n        \
                         return self._contract.read({raw_lit})\n\n    \
                     def {stem}_merkle_path(self, leaf: bytes, index: Optional[int] = None) -> Any:\n        \
                         return self._contract.merkle_path({raw_lit}, leaf, index)\n",
                )
                .map_err(render_err)?;
            }
            _ => {
                writeln!(
                    s,
                    "    def read_{stem}(self) -> Any:\n        \
                         return self._contract.read({raw_lit})\n",
                )
                .map_err(render_err)?;
            }
        }
    }
    Ok(())
}

fn py_return_annotation_and_call(
    circuit_name: &str,
    result_type: &TypeDescriptor,
    call_args: &str,
) -> (String, String) {
    let raw_lit = py_str(circuit_name);
    match result_type {
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            py_return_annotation_and_call(circuit_name, of, call_args)
        }
        TypeDescriptor::Tuple { types } if types.is_empty() => (
            "None".to_owned(),
            format!("self._contract.call({raw_lit}{call_args})"),
        ),
        TypeDescriptor::Boolean => (
            "bool".to_owned(),
            format!("return bool(self._contract.call({raw_lit}{call_args}))"),
        ),
        TypeDescriptor::Bytes { .. }
        | TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => (
            "bytes".to_owned(),
            format!("return bytes(self._contract.call({raw_lit}{call_args}))"),
        ),
        TypeDescriptor::Opaque { ts_type } if ts_type == "Uint8Array" => (
            "bytes".to_owned(),
            format!("return bytes(self._contract.call({raw_lit}{call_args}))"),
        ),
        TypeDescriptor::Opaque { ts_type } if ts_type == "string" => (
            "str".to_owned(),
            format!("return str(self._contract.call({raw_lit}{call_args}))"),
        ),
        TypeDescriptor::Counter | TypeDescriptor::Uint { .. } => (
            "int".to_owned(),
            format!("return int(self._contract.call({raw_lit}{call_args}))"),
        ),
        TypeDescriptor::Enum { name, .. } => (
            py_type(name),
            format!("return self._contract.call({raw_lit}{call_args})"),
        ),
        _ => (
            "Any".to_owned(),
            format!("return self._contract.call({raw_lit}{call_args})"),
        ),
    }
}

// =====================================================================
// Helpers
// =====================================================================

fn render_err(e: std::fmt::Error) -> RenderError {
    RenderError::new(LANG, e.to_string())
}

fn emit_circuit_dispatcher(s: &mut String, c: &CircuitModel<'_>) -> Result<(), RenderError> {
    let args_decl = if c.arguments.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = c
            .arguments
            .iter()
            .map(|a| format!("{}: {}", py_param(&a.name), descriptor_py(&a.arg_type)))
            .collect();
        format!(", {}", parts.join(", "))
    };
    let args_payload = payload_py(&c.payload, "");
    let ret = descriptor_py(c.result_type);
    let method = py_ident(c.name);
    let raw_lit = py_str(c.name);
    writeln!(
        s,
        "    async def {method}(self, ctx: CircuitContext{args_decl}) -> CircuitResults:\n        \
             return await run_circuit(self._executable, {raw_lit}, ctx, {args_payload})  # returns {ret}\n",
    )
    .map_err(render_err)?;
    Ok(())
}

fn emit_ledger_field_reader(
    s: &mut String,
    idx: usize,
    f: &moonproof_runtime_ir::ir::LedgerField,
) -> Result<(), RenderError> {
    let n = py_ident(&f.name);
    let line = match &f.storage {
        Storage::Counter => {
            format!("            {n}=int(handle.read_counter_field({idx})),")
        }
        Storage::Cell { .. } => {
            format!("            {n}=handle.read_cell_field({idx}),")
        }
        Storage::Map { .. } => {
            format!("            {n}=handle.read_map_field({idx}),")
        }
        Storage::Set { .. } => {
            format!("            {n}=handle.read_set_field({idx}),")
        }
        Storage::List { .. } => {
            format!("            {n}=handle.read_list_field({idx}),")
        }
        Storage::MerkleTree { .. } => {
            format!("            {n}=handle.read_merkle_tree_field({idx}),")
        }
        Storage::HistoricMerkleTree { .. } => {
            format!("            {n}=handle.read_historic_merkle_tree_field({idx}),")
        }
    };
    writeln!(s, "{line}").map_err(render_err)
}

fn ledger_field_py(storage: &Storage) -> String {
    match storage {
        Storage::Counter => "int".to_owned(),
        Storage::Cell { of } => format!("RuntimeValue  # decoded shape: {}", descriptor_py(of)),
        Storage::Map { key, value } => format!(
            "List[MapEntry]  # decoded shape: {{ key: {}, value: {} }}",
            descriptor_py(key),
            descriptor_py(value)
        ),
        Storage::Set { of } | Storage::List { of } => {
            format!("List[RuntimeValue]  # decoded shape: {}", descriptor_py(of))
        }
        Storage::MerkleTree { .. } => "MerkleTreeSnapshot".to_owned(),
        Storage::HistoricMerkleTree { .. } => "HistoricMerkleTreeSnapshot".to_owned(),
    }
}

pub(crate) fn descriptor_py(d: &TypeDescriptor) -> String {
    let leaves = moonproof_codegen_core::host_leaves("python");
    match d {
        TypeDescriptor::Boolean => leaves.boolean.clone(),
        // JubjubScalar and the secp field elements share Field's
        // 32-byte scalar surface; only range (and, for secp, atom
        // layout) differ, neither of which is visible in the host type.
        TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => leaves.field.clone(),
        // Curve points render by name, as they did when they were
        // `Opaque<'JubjubPoint'>` before compactc 0.33 promoted them.
        TypeDescriptor::JubjubPoint => "JubjubPoint".to_owned(),
        TypeDescriptor::Secp256k1Point => "Secp256k1Point".to_owned(),
        TypeDescriptor::Secp256r1Point => "Secp256r1Point".to_owned(),
        TypeDescriptor::Curve25519Point => "Curve25519Point".to_owned(),
        TypeDescriptor::Uint { maxval, .. } => leaves.uint_for(maxval).to_owned(),
        TypeDescriptor::Bytes { .. } => leaves.bytes.clone(),
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => leaves.opaque_string.clone(),
            "Uint8Array" => leaves.opaque_bytes.clone(),
            other => other.to_string(),
        },
        TypeDescriptor::Vector { elt_type, .. } => format!("List[{}]", descriptor_py(elt_type)),
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                "tuple".into()
            } else {
                format!(
                    "tuple[{}]",
                    types
                        .iter()
                        .map(descriptor_py)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeDescriptor::Struct { name, .. }
        | TypeDescriptor::Enum { name, .. }
        | TypeDescriptor::Alias { name, .. } => py_type(name),
        TypeDescriptor::Contract { .. } => leaves.contract.clone(),
        TypeDescriptor::Unknown => leaves.unknown.clone(),
        TypeDescriptor::Cell { of } => descriptor_py(of),
        TypeDescriptor::Counter => leaves.counter.clone(),
        TypeDescriptor::Map { key, value } => {
            format!("dict[{}, {}]", descriptor_py(key), descriptor_py(value))
        }
        TypeDescriptor::Set { of } => format!("set[{}]", descriptor_py(of)),
        TypeDescriptor::List { of } => format!("List[{}]", descriptor_py(of)),
        TypeDescriptor::MerkleTree { of, .. } => {
            format!("Any  # MerkleTree<{}>", descriptor_py(of))
        }
        TypeDescriptor::HistoricMerkleTree { of, .. } => {
            format!("Any  # HistoricMerkleTree<{}>", descriptor_py(of))
        }
    }
}

/// Render one nominal type. Collection order / dedup / recursion is
/// the model's job ([`BindingModel::nominals`]).
fn render_nominal(d: &TypeDescriptor, out: &mut String) {
    match d {
        TypeDescriptor::Struct { name, elements } => {
            let ty = py_type(name);
            let _ = writeln!(out, "@dataclass\nclass {ty}:");
            if elements.is_empty() {
                let _ = writeln!(out, "    pass");
            } else {
                for f in elements {
                    let _ = writeln!(
                        out,
                        "    {}: {}",
                        py_ident(&f.name),
                        descriptor_py(&f.field_type)
                    );
                }
            }
            let has_renamed_field = elements.iter().any(|f| py_ident(&f.name) != f.name);
            if has_renamed_field {
                let _ = writeln!(out, "\n    def to_runtime_value(self) -> RuntimeValue:");
                let _ = writeln!(out, "        return to_runtime_value({{");
                for f in elements {
                    let field = py_ident(&f.name);
                    let _ = writeln!(out, "            {}: self.{field},", py_str(&f.name));
                }
                let _ = writeln!(out, "        }})");
            }
            if crate::is_oz_either_struct(name, elements) {
                let _ = writeln!(
                    out,
                    "\n    @classmethod\n    \
                     def coin_public_key(cls, key_bytes: bytes) -> {ty}:\n        \
                         return cls(is_left=True, left=ZswapCoinPublicKey(bytes=key_bytes), right=ContractAddress(bytes=bytes(32)))\n\n    \
                     @classmethod\n    \
                     def contract(cls, addr_bytes: bytes) -> {ty}:\n        \
                         return cls(is_left=False, left=ZswapCoinPublicKey(bytes=bytes(32)), right=ContractAddress(bytes=addr_bytes))"
                );
            }
            let _ = writeln!(out);
        }
        TypeDescriptor::Enum { name, elements } => {
            let ty = py_type(name);
            let lits: Vec<String> = elements.iter().map(|v| py_str(v)).collect();
            let _ = writeln!(
                out,
                "from typing import Literal\n{ty} = Literal[{}]\n",
                lits.join(", ")
            );
        }
        _ => {}
    }
}
