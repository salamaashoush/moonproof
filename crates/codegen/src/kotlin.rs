//! In-process Kotlin emitter — turns a [`TypedContractIR`] into a
//! single `<name>.kt` source file.
//!
//! Generated code depends ONLY on the `UniFFI` bindgen output of
//! `moonproof-ffi`. Lifecycle helpers come from the SDK module.

use std::fmt::Write as _;

use moonproof_codegen_core::{
    is_ascii_ident, to_camel, to_pascal, value_conv, BindingModel, CircuitModel, PayloadShape,
    TypedContractIR, ValueConv,
};
use moonproof_runtime_ir::ir::{Argument, Storage, TypeDescriptor};

use crate::{pascal_case, snake_case, EmittedContract, RenderError};

const LANG: &str = "kotlin";

fn escape_kt_keyword(ident: &str) -> String {
    const KT_KEYWORDS: &[&str] = &[
        "as",
        "break",
        "class",
        "continue",
        "do",
        "else",
        "false",
        "for",
        "fun",
        "if",
        "in",
        "interface",
        "is",
        "null",
        "object",
        "package",
        "return",
        "super",
        "this",
        "throw",
        "true",
        "try",
        "typealias",
        "typeof",
        "val",
        "var",
        "when",
        "while",
    ];
    if KT_KEYWORDS.contains(&ident) {
        format!("`{ident}`")
    } else {
        ident.to_owned()
    }
}

fn kt_stem(raw: &str) -> String {
    if is_ascii_ident(raw) {
        raw.to_owned()
    } else {
        to_camel(raw)
    }
}

fn kt_ident(raw: &str) -> String {
    escape_kt_keyword(&kt_stem(raw))
}

fn kt_param(raw: &str) -> String {
    let id = kt_ident(raw);
    if id == "ctx" {
        "ctx_".to_owned()
    } else {
        id
    }
}

pub(crate) fn kt_member_key(raw: &str) -> String {
    let base = to_camel(raw);
    if base == "_" {
        return base;
    }
    escape_kt_keyword(&base)
}

pub(crate) fn kt_param_key(raw: &str) -> String {
    let id = kt_member_key(raw);
    if id == "ctx" {
        "ctx_".to_owned()
    } else {
        id
    }
}

pub(crate) fn kt_type(raw: &str) -> String {
    let base = if is_ascii_ident(raw) {
        raw.to_owned()
    } else {
        to_pascal(raw)
    };
    if base == "_" {
        return base;
    }
    escape_kt_keyword(&base)
}

fn kt_package_seg(raw: &str) -> String {
    let mut seg = snake_case(raw);
    if seg.is_empty() || seg == "_" {
        return "contract".to_owned();
    }
    if seg.as_bytes()[0].is_ascii_digit() {
        seg.insert(0, '_');
    }
    escape_kt_keyword(&seg)
}

fn kt_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Kotlin expression lowering `expr` (a host-typed value) into a
/// `RuntimeValue`. See [`moonproof_codegen_core::convert`] for why each
/// descriptor lands on the variant it does.
fn conv_kt(conv: &ValueConv, expr: &str) -> String {
    match conv {
        ValueConv::Identity => expr.to_owned(),
        ValueConv::Bool => format!("RuntimeValue.Bool({expr})"),
        ValueConv::Int => format!("RuntimeValue.Int({expr}.toString())"),
        ValueConv::Field | ValueConv::Bytes => format!("RuntimeValue.Bytes({expr})"),
        ValueConv::Str => format!("RuntimeValue.Str({expr})"),
        // Nominals carry their own converter, emitted next to the
        // declaration — keeps a deeply nested record from inlining its
        // whole shape at every call site.
        ValueConv::Struct { .. } | ValueConv::EnumName { .. } => {
            format!("{expr}.toRuntimeValue()")
        }
        ValueConv::Vector(inner) => {
            format!(
                "RuntimeValue.Array({expr}.map {{ {} }})",
                conv_kt(inner, "it")
            )
        }
        ValueConv::Tuple(parts) => {
            let items: Vec<String> = if parts.len() == 1 {
                vec![conv_kt(&parts[0], expr)]
            } else {
                parts
                    .iter()
                    .zip(TUPLE_ACCESSORS_KT)
                    .map(|(c, acc)| conv_kt(c, &format!("{expr}.{acc}")))
                    .collect()
            };
            format!("RuntimeValue.Array(listOf({}))", items.join(", "))
        }
        ValueConv::JubjubPoint | ValueConv::Curve25519Point => format!(
            "RuntimeValue.Object(listOf(\
             RuntimeValueEntry(\"x\", RuntimeValue.Bytes({expr}.x)), \
             RuntimeValueEntry(\"y\", RuntimeValue.Bytes({expr}.y))))"
        ),
        ValueConv::Secp256k1Point | ValueConv::Secp256r1Point => format!(
            "RuntimeValue.Object(listOf(\
             RuntimeValueEntry(\"x\", RuntimeValue.Bytes({expr}.x)), \
             RuntimeValueEntry(\"y\", RuntimeValue.Bytes({expr}.y)), \
             RuntimeValueEntry(\"identity\", RuntimeValue.Bool({expr}.identity))))"
        ),
        ValueConv::ContractAddress => format!(
            "RuntimeValue.Object(listOf(\
             RuntimeValueEntry(\"bytes\", RuntimeValue.Bytes({expr}))))"
        ),
    }
}

/// `descriptor_kt` renders a tuple as `Pair`/`Triple`, which only
/// reach three members. Beyond that the host type itself is
/// unrepresentable, so codegen refuses rather than emitting an
/// accessor that does not exist.
const TUPLE_ACCESSORS_KT: [&str; 3] = ["first", "second", "third"];

/// Lower one circuit/constructor argument.
fn arg_conv_kt(a: &Argument, expr: &str) -> Result<String, RenderError> {
    let conv = value_conv(&a.arg_type).map_err(|e| RenderError::new(LANG, e.to_string()))?;
    if let ValueConv::Tuple(parts) = &conv {
        if parts.len() > TUPLE_ACCESSORS_KT.len() {
            return Err(RenderError::new(
                LANG,
                format!(
                    "argument `{}` is a {}-tuple; Kotlin bindings render tuples as Pair/Triple, \
                     which stop at {}",
                    a.name,
                    parts.len(),
                    TUPLE_ACCESSORS_KT.len()
                ),
            ));
        }
    }
    Ok(conv_kt(&conv, expr))
}

/// The single `RuntimeValue` an argument list lowers into.
fn payload_kt(
    payload: &PayloadShape<'_>,
    arguments: &[Argument],
    prefix: &str,
) -> Result<String, RenderError> {
    let arg_expr = |n: &str| -> String {
        if prefix.is_empty() {
            kt_param(n)
        } else {
            format!("{prefix}.{}", kt_ident(n))
        }
    };
    Ok(match payload {
        PayloadShape::Null => "RuntimeValue.Null".to_owned(),
        PayloadShape::Single(n) => {
            let a = argument_named(arguments, n)?;
            arg_conv_kt(a, &arg_expr(n))?
        }
        PayloadShape::Array(names) => {
            let mut items = Vec::with_capacity(names.len());
            for n in names {
                let a = argument_named(arguments, n)?;
                items.push(arg_conv_kt(a, &arg_expr(n))?);
            }
            format!("RuntimeValue.Array(listOf({}))", items.join(", "))
        }
    })
}

fn argument_named<'a>(arguments: &'a [Argument], name: &str) -> Result<&'a Argument, RenderError> {
    arguments.iter().find(|a| a.name == name).ok_or_else(|| {
        RenderError::new(
            LANG,
            format!("payload names argument `{name}`, which the circuit does not declare"),
        )
    })
}

pub fn emit(typed: &TypedContractIR) -> crate::Result<EmittedContract> {
    let name = &typed.contract_name;
    let cap = kt_type(&pascal_case(name));
    let pkg_seg = kt_package_seg(name);
    // kotlin keeps its own pascal_case call above (identical output to
    // the model's) so the package-segment derivation stays local.
    // Project-scoped Kotlin package: `<project>.contracts.<name>`.
    // `[project] name` from moonproof.toml drives the prefix so two
    // moonproof projects on the same classpath don't share a top-
    // level package. Empty project_name falls back to `app.contracts.*`
    // so emitted source still compiles in standalone fixtures.
    let project_pkg = if typed.project_name.is_empty() {
        "app".to_owned()
    } else {
        kt_package_seg(&typed.project_name)
    };
    let model = BindingModel::build(typed).map_err(|e| RenderError::new(LANG, e.to_string()))?;

    let mut s = String::new();

    write_preamble(&mut s, &model, &project_pkg, &pkg_seg)?;

    // Nominal type emit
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
    write_contract_class(&mut s, &model, name, &cap)?;

    // Circuits class with per-circuit suspend funs.
    writeln!(
        s,
        "class {cap}Circuits(private val executable: IrExecutable) {{"
    )
    .map_err(render_err)?;
    for c in &model.circuits {
        emit_circuit_dispatcher(&mut s, c)?;
    }
    writeln!(s, "}}\n").map_err(render_err)?;

    write_handle_class(&mut s, &model, &cap)?;

    Ok(EmittedContract {
        source: s,
        source_filename: format!("{name}.kt"),
        runtime_ir_cbor: Vec::new(),
        runtime_ir_filename: format!("{name}.mpir"),
    })
}

fn write_preamble(
    s: &mut String,
    model: &BindingModel<'_>,
    project_pkg: &str,
    pkg_seg: &str,
) -> Result<(), RenderError> {
    writeln!(
        s,
        "// AUTO-GENERATED by moonproof-codegen v{ver} from\n\
         //   compactc:  {cv}\n\
         //   language:  {lv}\n\
         //   runtime:   {rv}\n\
         //   schema:    v{sv}\n\
         // Do not edit by hand. Re-run `moonproof codegen --lang kotlin`\n\
         // after compactc.",
        ver = env!("CARGO_PKG_VERSION"),
        cv = model.meta.compiler_version,
        lv = model.meta.language_version,
        rv = model.meta.runtime_version,
        sv = model.meta.schema_version,
    )
    .map_err(render_err)?;
    writeln!(s).map_err(render_err)?;

    // Per-contract subpackage so multiple contracts in the same
    // project don't share a top-level namespace. Caller imports as
    // `<project>.contracts.<name>.<Cap>`. Project prefix comes from
    // `[project] name` in moonproof.toml.
    let mut runtime_imports = vec![
        "ContractStateHandle",
        "HistoricMerkleTreeSnapshot",
        "IrExecutable",
        "MapEntry",
        "MerkleTreeSnapshot",
        "Receipt",
        "RuntimeValue",
        "RuntimeValueEntry",
        "Witnesses",
    ];
    runtime_imports.extend(model.curve_points.iter().copied());
    runtime_imports.sort_unstable();
    let runtime_imports = runtime_imports.iter().fold(String::new(), |mut out, n| {
        let _ = writeln!(out, "import uniffi.moonproof.{n}");
        out
    });
    writeln!(
        s,
        "package {project_pkg}.contracts.{pkg_seg}\n\n\
         import io.moonproof.Chain\n\
         import io.moonproof.CircuitContext\n\
         import io.moonproof.CircuitResults\n\
         import io.moonproof.ConstructorContext\n\
         import io.moonproof.ConstructorResult\n\
         import io.moonproof.Contract\n\
         import io.moonproof.ContractHandle\n\
         import io.moonproof.runCircuit\n\
         import io.moonproof.runInitialize\n\
         {runtime_imports}\
         import java.util.Base64\n"
    )
    .map_err(render_err)
}

fn write_args_class(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    let rv_expr = payload_kt(
        &model.constructor.payload,
        model.constructor.arguments,
        "this",
    )?;
    if model.constructor.arguments.is_empty() {
        writeln!(
            s,
            "class {cap}Args {{\n    fun toRuntimeValue(): RuntimeValue = {rv_expr}\n}}\n"
        )
        .map_err(render_err)?;
    } else {
        writeln!(s, "data class {cap}Args(").map_err(render_err)?;
        for a in model.constructor.arguments {
            writeln!(
                s,
                "    val {}: {},",
                kt_ident(&a.name),
                descriptor_kt(&a.arg_type)
            )
            .map_err(render_err)?;
        }
        writeln!(
            s,
            ") {{\n    fun toRuntimeValue(): RuntimeValue = {rv_expr}\n}}\n"
        )
        .map_err(render_err)?;
    }
    Ok(())
}

fn write_ledger_class(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    // <Cap>Ledger data class — prefixed so multi-contract imports
    // don't collide on a generic `Ledger` symbol. A contract with no
    // public ledger fields gets a plain class: Kotlin rejects a `data
    // class` with an empty primary constructor.
    let exported = model.exported_ledger();
    if exported.is_empty() {
        writeln!(s, "class {cap}Ledger\n").map_err(render_err)?;
    } else {
        writeln!(s, "data class {cap}Ledger(").map_err(render_err)?;
        for (_, f) in exported {
            let ty = ledger_field_kt(&f.storage);
            writeln!(s, "    val {}: {ty},", kt_ident(&f.name)).map_err(render_err)?;
        }
        writeln!(s, ")\n").map_err(render_err)?;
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
    let name_lit = kt_str(name);
    let provable_list = model
        .meta
        .provable_circuits
        .iter()
        .map(|n| kt_str(n))
        .collect::<Vec<_>>()
        .join(", ");

    let ctor_args_decl = if model.constructor.arguments.is_empty() {
        String::new()
    } else {
        format!(", args: {cap}Args")
    };
    let ctor_args_payload = payload_kt(
        &model.constructor.payload,
        model.constructor.arguments,
        "args",
    )?;

    let exported_ledger = model.exported_ledger();
    let ledger_body = build_kt_ledger_body(&exported_ledger, cap)?;

    // Per-contract metadata lives in the class's companion object so
    // multi-contract projects access it as `Counter.CONTRACT_NAME`,
    // `Registry.CONTRACT_NAME` — no top-level collision.
    let mut vk_lines = String::new();
    for (k, v) in &model.meta.verifier_key_digests {
        let _ = writeln!(vk_lines, "            {} to {},", kt_str(k), kt_str(v));
    }

    writeln!(
        s,
        "class {cap}(witnesses: Witnesses) {{\n    \
             companion object {{\n        \
                 const val CONTRACT_NAME: String = {name_lit}\n        \
                 val PROVABLE_CIRCUITS: List<String> = listOf({provable_list})\n        \
                 val VERIFIER_KEY_DIGESTS: Map<String, String> = mapOf(\n{vk_lines}        \
                 )\n        \
                 /** contract.mpir bytes, base64-encoded. */\n        \
                 const val RUNTIME_IR_CBOR_BASE64: String = \"{cbor_b64}\"\n\n        \
                 /** Deploy this contract on [chain] and return a typed handle. */\n        \
                 suspend fun deploy(\n            \
                     chain: Chain,\n            \
                     account: String? = null,\n            \
                     args: Any? = null,\n            \
                     privateState: Any? = null,\n            \
                     witnesses: Witnesses? = null,\n        \
                 ): {cap}Handle = {cap}Handle(chain.deploy(CONTRACT_NAME, account, args, privateState, witnesses))\n\n        \
                 /** Deploy this contract on [chain] with typed constructor [args] and return a typed handle. */\n        \
                 suspend fun deploy(\n            \
                     chain: Chain,\n            \
                     args: {cap}Args,\n            \
                     account: String? = null,\n            \
                     privateState: Any? = null,\n            \
                     witnesses: Witnesses? = null,\n        \
                 ): {cap}Handle = {cap}Handle(chain.deploy(CONTRACT_NAME, account, args.toRuntimeValue(), privateState, witnesses))\n\n        \
                 /** Attach to an already-deployed instance on [chain]. */\n        \
                 suspend fun join(\n            \
                     chain: Chain,\n            \
                     address: String,\n            \
                     privateState: Any? = null,\n            \
                     witnesses: Witnesses? = null,\n        \
                 ): {cap}Handle = {cap}Handle(chain.join(CONTRACT_NAME, address, privateState, witnesses))\n    \
             }}\n\n    \
             val witnessesCallback: Witnesses = witnesses\n    \
             val runtimeIrCborBytes: ByteArray = Base64.getDecoder().decode(RUNTIME_IR_CBOR_BASE64)\n    \
             private val executable: IrExecutable = IrExecutable.fromCborSlice(runtimeIrCborBytes, witnesses)\n    \
             private val ledgerSchemas: uniffi.moonproof.LedgerSchemasHandle = executable.ledgerSchemas()\n    \
             val circuits: {cap}Circuits = {cap}Circuits(executable)\n    \
             val impureCircuits: {cap}Circuits = circuits\n    \
             val provableCircuits: {cap}Circuits = circuits\n\n    \
             suspend fun initialState(ctx: ConstructorContext{ctor_args_decl}): ConstructorResult =\n        \
                 executable.runInitialize(ctx, {ctor_args_payload})\n\n    \
             fun ledger(state: ByteArray): {cap}Ledger {{\n        \
                 val handle = ContractStateHandle.fromBytesWithSchemas(state, ledgerSchemas)\n{ledger_body}    \
             }}\n\
         }}\n"
    )
    .map_err(render_err)
}

fn emit_circuit_dispatcher(s: &mut String, c: &CircuitModel<'_>) -> Result<(), RenderError> {
    let args_decl = if c.arguments.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = c
            .arguments
            .iter()
            .map(|a| format!("{}: {}", kt_param(&a.name), descriptor_kt(&a.arg_type)))
            .collect();
        format!(", {}", parts.join(", "))
    };
    let args_payload = payload_kt(&c.payload, c.arguments, "")?;
    let method = kt_ident(c.name);
    let raw_lit = kt_str(c.name);
    writeln!(
        s,
        "    suspend fun {method}(ctx: CircuitContext{args_decl}): CircuitResults =\n        \
             executable.runCircuit({raw_lit}, ctx, {args_payload})",
    )
    .map_err(render_err)?;
    Ok(())
}

fn build_kt_ledger_body(
    ledger: &[(usize, &moonproof_runtime_ir::ir::LedgerField)],
    cap: &str,
) -> Result<String, RenderError> {
    let mut body = String::new();
    if ledger.is_empty() {
        writeln!(body, "        return {cap}Ledger()").map_err(render_err)?;
        return Ok(body);
    }
    writeln!(body, "        return {cap}Ledger(").map_err(render_err)?;
    for &(idx, f) in ledger {
        let n = kt_ident(&f.name);
        let line = match &f.storage {
            // Counter is u128 on the Rust side; the FFI marshals it
            // as a decimal string (UniFFI 0.31's FFI tops at u64).
            // Exact-width u64 spelling, matching the runtime counter.
            // arbitrary-precision and matches the source semantics.
            Storage::Counter => {
                format!("            {n} = handle.readCounterField({idx}u).toULong(),")
            }
            Storage::Cell { .. } => {
                format!("            {n} = handle.readCellField({idx}u),")
            }
            Storage::Map { .. } => {
                format!("            {n} = handle.readMapField({idx}u),")
            }
            Storage::Set { .. } => {
                format!("            {n} = handle.readSetField({idx}u),")
            }
            Storage::List { .. } => {
                format!("            {n} = handle.readListField({idx}u),")
            }
            Storage::MerkleTree { .. } => {
                format!("            {n} = handle.readMerkleTreeField({idx}u),")
            }
            Storage::HistoricMerkleTree { .. } => {
                format!("            {n} = handle.readHistoricMerkleTreeField({idx}u),")
            }
        };
        writeln!(body, "{line}").map_err(render_err)?;
    }
    writeln!(body, "        )").map_err(render_err)?;
    Ok(body)
}

fn render_err(e: std::fmt::Error) -> RenderError {
    RenderError::new(LANG, e.to_string())
}

fn write_handle_class(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    writeln!(
        s,
        "/** Typed handle to a deployed or joined [{cap}] contract on a [Chain]. */\n\
         class {cap}Handle(contract: Contract) : ContractHandle(contract) {{\n    \
             fun asAccount(name: String): {cap}Handle = {cap}Handle(contract.asAccount(name))\n"
    )
    .map_err(render_err)?;

    for c in &model.circuits {
        let args_decl: String = c
            .arguments
            .iter()
            .map(|a| format!("{}: {}", kt_param(&a.name), descriptor_kt(&a.arg_type)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut rv_items = Vec::with_capacity(c.arguments.len());
        for a in c.arguments {
            rv_items.push(arg_conv_kt(a, &kt_param(&a.name))?);
        }
        let call_args = if rv_items.is_empty() {
            String::new()
        } else {
            format!(", {}", rv_items.join(", "))
        };
        let method = kt_ident(c.name);
        let stem = kt_stem(c.name);
        let n_pas = to_pascal(c.name);
        let raw_lit = kt_str(c.name);
        let (ret_ty, call_expr) = kt_return_decode(c.name, c.result_type, &call_args);
        writeln!(
            s,
            "    suspend fun {method}({args_decl}): {ret_ty} = {call_expr}\n    \
             suspend fun {stem}Tx({args_decl}): Receipt = contract.tx({raw_lit}{call_args})\n    \
             suspend fun prove{n_pas}({args_decl}): ByteArray = contract.prove({raw_lit}{call_args})\n",
        )
        .map_err(render_err)?;
    }

    for (_, f) in model.exported_ledger() {
        let f_pas = to_pascal(&f.name);
        let f_stem = kt_stem(&f.name);
        let raw_lit = kt_str(&f.name);
        match &f.storage {
            Storage::Counter => {
                writeln!(
                    s,
                    "    suspend fun read{f_pas}(): Long = contract.readLong({raw_lit})",
                )
                .map_err(render_err)?;
            }
            Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. } => {
                writeln!(
                    s,
                    "    suspend fun read{f_pas}(): Any? = contract.read({raw_lit})\n    \
                     suspend fun {f_stem}MerklePath(leaf: ByteArray, index: ULong? = null): RuntimeValue? =\n        \
                         contract.merklePath({raw_lit}, leaf, index)",
                )
                .map_err(render_err)?;
            }
            _ => {
                writeln!(
                    s,
                    "    suspend fun read{f_pas}(): Any? = contract.read({raw_lit})",
                )
                .map_err(render_err)?;
            }
        }
    }

    writeln!(s, "}}\n").map_err(render_err)
}

fn kt_return_decode(
    circuit_name: &str,
    result_type: &TypeDescriptor,
    call_args: &str,
) -> (String, String) {
    let raw_lit = kt_str(circuit_name);
    match result_type {
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            kt_return_decode(circuit_name, of, call_args)
        }
        TypeDescriptor::Tuple { types } if types.is_empty() => (
            "Unit".to_owned(),
            format!("run {{ contract.call({raw_lit}{call_args}); Unit }}"),
        ),
        TypeDescriptor::Boolean => (
            "Boolean".to_owned(),
            format!("contract.call({raw_lit}{call_args}) as Boolean"),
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
            "ByteArray".to_owned(),
            format!("contract.call({raw_lit}{call_args}) as ByteArray"),
        ),
        TypeDescriptor::Opaque { ts_type } if ts_type == "Uint8Array" => (
            "ByteArray".to_owned(),
            format!("contract.call({raw_lit}{call_args}) as ByteArray"),
        ),
        TypeDescriptor::Opaque { ts_type } if ts_type == "string" => (
            "String".to_owned(),
            format!("contract.call({raw_lit}{call_args}) as String"),
        ),
        TypeDescriptor::Counter | TypeDescriptor::Uint { .. } => (
            "java.math.BigInteger".to_owned(),
            format!("contract.call({raw_lit}{call_args}) as java.math.BigInteger"),
        ),
        TypeDescriptor::Enum { name, elements } => {
            let ty = kt_type(name);
            let decode_fn = if elements.iter().any(|v| kt_type(v) != *v) {
                "fromWire"
            } else {
                "valueOf"
            };
            (
                ty.clone(),
                format!("{ty}.{decode_fn}(contract.call({raw_lit}{call_args}) as String)"),
            )
        }
        _ => (
            "Any?".to_owned(),
            format!("contract.call({raw_lit}{call_args})"),
        ),
    }
}

fn ledger_field_kt(storage: &Storage) -> String {
    // Map ledger field types to the runtime-ffi typed records.
    // `Cell`/`Set`/`List` values come back as `RuntimeValue` (the
    // typed sum from runtime-ffi); the inner descriptor tells the
    // user which variant to expect.
    match storage {
        Storage::Counter => "ULong".into(),
        Storage::Cell { .. } => "RuntimeValue".into(),
        Storage::Map { .. } => "List<MapEntry>".into(),
        Storage::Set { .. } | Storage::List { .. } => "List<RuntimeValue>".into(),
        Storage::MerkleTree { .. } => "MerkleTreeSnapshot".into(),
        Storage::HistoricMerkleTree { .. } => "HistoricMerkleTreeSnapshot".into(),
    }
}

pub(crate) fn descriptor_kt(d: &TypeDescriptor) -> String {
    let leaves = moonproof_codegen_core::host_leaves("kotlin");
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
        TypeDescriptor::Vector { elt_type, .. } => format!("List<{}>", descriptor_kt(elt_type)),
        TypeDescriptor::Tuple { types } => match types.as_slice() {
            [] => "Unit".into(),
            [only] => descriptor_kt(only),
            [a, b] => format!("Pair<{}, {}>", descriptor_kt(a), descriptor_kt(b)),
            [a, b, c] => format!(
                "Triple<{}, {}, {}>",
                descriptor_kt(a),
                descriptor_kt(b),
                descriptor_kt(c)
            ),
            _ => "List<Any?>".into(),
        },
        TypeDescriptor::Struct { name, .. }
        | TypeDescriptor::Enum { name, .. }
        | TypeDescriptor::Alias { name, .. } => kt_type(name),
        TypeDescriptor::Contract { .. } => leaves.contract.clone(),
        TypeDescriptor::Unknown => leaves.unknown.clone(),
        TypeDescriptor::Cell { of } => descriptor_kt(of),
        TypeDescriptor::Counter => leaves.counter.clone(),
        TypeDescriptor::Map { key, value } => {
            format!("Map<{}, {}>", descriptor_kt(key), descriptor_kt(value))
        }
        TypeDescriptor::Set { of } => format!("Set<{}>", descriptor_kt(of)),
        TypeDescriptor::List { of } => format!("List<{}>", descriptor_kt(of)),
        TypeDescriptor::MerkleTree { .. } | TypeDescriptor::HistoricMerkleTree { .. } => {
            "Any".into()
        }
    }
}

/// Render one nominal type. Collection order / dedup / recursion is
/// the model's job ([`BindingModel::nominals`]).
fn render_nominal(d: &TypeDescriptor, out: &mut String) {
    match d {
        TypeDescriptor::Struct { name, elements } => {
            let ty = kt_type(name);
            if elements.is_empty() {
                let _ = writeln!(out, "class {ty}\n");
                let _ = writeln!(out, "fun {ty}.toRuntimeValue(): RuntimeValue =");
                let _ = writeln!(out, "    RuntimeValue.Object(emptyList())\n");
                return;
            }
            let _ = writeln!(out, "data class {ty}(");
            for f in elements {
                let _ = writeln!(
                    out,
                    "    val {}: {},",
                    kt_ident(&f.name),
                    descriptor_kt(&f.field_type)
                );
            }
            if crate::is_oz_either_struct(name, elements) {
                let _ = writeln!(
                    out,
                    ") {{\n    companion object {{\n        \
                         fun coinPublicKey(bytes: ByteArray): {ty} = {ty}(\n            \
                             is_left = true,\n            \
                             left = ZswapCoinPublicKey(bytes),\n            \
                             right = ContractAddress(ByteArray(32)),\n        \
                         )\n\n        \
                         fun contract(bytes: ByteArray): {ty} = {ty}(\n            \
                             is_left = false,\n            \
                             left = ZswapCoinPublicKey(ByteArray(32)),\n            \
                             right = ContractAddress(bytes),\n        \
                         )\n    }}\n}}\n"
                );
            } else {
                let _ = writeln!(out, ")\n");
            }

            // Lowering to the FFI's `RuntimeValue`. Emitted as an
            // extension so the data class stays a plain record.
            let _ = writeln!(out, "fun {ty}.toRuntimeValue(): RuntimeValue =");
            let _ = writeln!(out, "    RuntimeValue.Object(listOf(");
            for f in elements {
                // A field whose descriptor has no lowering cannot
                // appear in a value the FFI accepts; passing the field
                // through unchanged surfaces that at the Kotlin type
                // check rather than silently mis-encoding.
                let field_id = kt_ident(&f.name);
                let inner = value_conv(&f.field_type).map_or_else(
                    |_| format!("this.{field_id}"),
                    |c| conv_kt(&c, &format!("this.{field_id}")),
                );
                let _ = writeln!(
                    out,
                    "        RuntimeValueEntry({}, {inner}),",
                    kt_str(&f.name)
                );
            }
            let _ = writeln!(out, "    ))\n");
        }
        TypeDescriptor::Enum { name, elements } => {
            let ty = kt_type(name);
            let needs_wire = elements.iter().any(|v| kt_type(v) != *v);
            if needs_wire {
                let _ = writeln!(out, "enum class {ty}(val wireName: String) {{");
                for (idx, v) in elements.iter().enumerate() {
                    let sep = if idx + 1 == elements.len() { ";" } else { "," };
                    let _ = writeln!(out, "    {}({}){sep}", kt_type(v), kt_str(v));
                }
                let _ = writeln!(
                    out,
                    "\n    companion object {{\n        \
                         fun fromWire(wire: String): {ty} = entries.first {{ it.wireName == wire }}\n    \
                     }}\n}}\n"
                );
                let _ = writeln!(
                    out,
                    "fun {ty}.toRuntimeValue(): RuntimeValue = RuntimeValue.Str(this.wireName)\n"
                );
            } else {
                let _ = writeln!(out, "enum class {ty} {{");
                for v in elements {
                    let _ = writeln!(out, "    {v},");
                }
                let _ = writeln!(out, "}}\n");
                // `encode_enum` resolves the variant by name, not ordinal.
                let _ = writeln!(
                    out,
                    "fun {ty}.toRuntimeValue(): RuntimeValue = RuntimeValue.Str(this.name)\n"
                );
            }
        }
        _ => {}
    }
}
