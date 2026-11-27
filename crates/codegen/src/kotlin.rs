//! In-process Kotlin emitter — turns a [`TypedContractIR`] into a
//! single `<name>.kt` source file.
//!
//! Generated code depends ONLY on the `UniFFI` bindgen output of
//! `moonproof-ffi`. Lifecycle helpers come from the SDK module.

use std::fmt::Write as _;

use moonproof_codegen_core::{
    value_conv, BindingModel, CircuitModel, PayloadShape, TypedContractIR, ValueConv,
};
use moonproof_runtime_ir::ir::{Argument, Storage, TypeDescriptor};

use crate::{pascal_case, snake_case, EmittedContract, RenderError};

const LANG: &str = "kotlin";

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
            let items: Vec<String> = parts
                .iter()
                .zip(TUPLE_ACCESSORS_KT)
                .map(|(c, acc)| conv_kt(c, &format!("{expr}.{acc}")))
                .collect();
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
            n.to_owned()
        } else {
            format!("{prefix}.{n}")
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
    let cap = pascal_case(name);
    let pkg_seg = snake_case(name);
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
        snake_case(&typed.project_name)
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
    write_context_records(&mut s)?;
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
        runtime_ir_filename: format!("{name}.runtime-ir.cbor"),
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
         import io.moonproof.Contract\n\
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
    if model.constructor.arguments.is_empty() {
        writeln!(s, "class {cap}Args\n").map_err(render_err)?;
    } else {
        writeln!(s, "data class {cap}Args(").map_err(render_err)?;
        for a in model.constructor.arguments {
            writeln!(s, "    val {}: {},", a.name, descriptor_kt(&a.arg_type))
                .map_err(render_err)?;
        }
        writeln!(s, ")\n").map_err(render_err)?;
    }
    Ok(())
}

fn write_context_records(s: &mut String) -> Result<(), RenderError> {
    writeln!(
        s,
        "data class CircuitContext(\n    \
             val contractAddressBytes: ByteArray,\n    \
             val contractStateBytes: ByteArray,\n    \
             val privateState: Any,\n    \
             val coinPublicKeyBytes: ByteArray,\n    \
             val currentTimeSecs: Long,\n    \
             val ledgerParametersBytes: ByteArray? = null,\n\
         )\n"
    )
    .map_err(render_err)?;

    writeln!(
        s,
        "data class CircuitResults(\n    \
             val result: Any,\n    \
             val context: CircuitContext,\n    \
             val inputBytes: ByteArray,\n    \
             val outputBytes: ByteArray,\n\
         )\n"
    )
    .map_err(render_err)?;

    writeln!(
        s,
        "data class ConstructorContext(\n    \
             val initialPrivateState: Any,\n    \
             val coinPublicKeyBytes: ByteArray,\n    \
             val signingKeyBytes: ByteArray? = null,\n\
         )\n"
    )
    .map_err(render_err)?;

    writeln!(
        s,
        "data class ConstructorResult(\n    \
             val initialContractStateBytes: ByteArray,\n    \
             val initialPrivateState: Any,\n\
         )\n"
    )
    .map_err(render_err)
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
            writeln!(s, "    val {}: {ty},", f.name).map_err(render_err)?;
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
    let provable_list = model
        .meta
        .provable_circuits
        .iter()
        .map(|n| format!("\"{n}\""))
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
        let _ = writeln!(vk_lines, "            \"{k}\" to \"{v}\",");
    }

    writeln!(
        s,
        "class {cap}(witnesses: Witnesses) {{\n    \
             companion object {{\n        \
                 const val CONTRACT_NAME: String = \"{name}\"\n        \
                 val PROVABLE_CIRCUITS: List<String> = listOf({provable_list})\n        \
                 val VERIFIER_KEY_DIGESTS: Map<String, String> = mapOf(\n{vk_lines}        \
                 )\n        \
                 /** runtime-ir.cbor bytes, base64-encoded. */\n        \
                 const val RUNTIME_IR_CBOR_BASE64: String = \"{cbor_b64}\"\n\n        \
                 /** Deploy this contract on [chain] and return a typed handle. */\n        \
                 suspend fun deploy(\n            \
                     chain: Chain,\n            \
                     account: String? = null,\n            \
                     args: Any? = null,\n            \
                     privateState: Any? = null,\n            \
                     witnesses: Witnesses? = null,\n        \
                 ): {cap}Handle = {cap}Handle(chain.deploy(CONTRACT_NAME, account, args, privateState, witnesses))\n\n        \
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
             suspend fun initialState(ctx: ConstructorContext{ctor_args_decl}): ConstructorResult {{\n        \
                 val record = uniffi.moonproof.ConstructorContextRecord(\n            \
                     initialPrivateState = ctx.initialPrivateState as RuntimeValue,\n            \
                     coinPublicKeyBytes = ctx.coinPublicKeyBytes,\n            \
                     signingKeyBytes = ctx.signingKeyBytes,\n        \
                 )\n        \
                 val res = executable.initialize(record, {ctor_args_payload})\n        \
                 return ConstructorResult(\n            \
                     initialContractStateBytes = res.initialContractStateBytes,\n            \
                     initialPrivateState = res.initialPrivateState,\n        \
                 )\n    \
             }}\n\n    \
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
            .map(|a| format!("{}: {}", a.name, descriptor_kt(&a.arg_type)))
            .collect();
        format!(", {}", parts.join(", "))
    };
    let args_payload = payload_kt(&c.payload, c.arguments, "")?;
    writeln!(
        s,
        "    suspend fun {n}(ctx: CircuitContext{args_decl}): CircuitResults {{\n        \
             val record = uniffi.moonproof.CircuitCallContextRecord(\n            \
                 contractAddressBytes = ctx.contractAddressBytes,\n            \
                 privateState = ctx.privateState as RuntimeValue,\n            \
                 coinPublicKeyBytes = ctx.coinPublicKeyBytes,\n            \
                 currentTimeSecs = ctx.currentTimeSecs,\n            \
                 ledgerParametersBytes = ctx.ledgerParametersBytes,\n        \
             )\n        \
             val res = executable.executeCircuit(\"{n}\", record, ctx.contractStateBytes, {args_payload})\n        \
             val nextCtx = ctx.copy(\n            \
                 contractStateBytes = res.nextContractStateBytes,\n            \
                 privateState = res.nextPrivateState,\n        \
             )\n        \
             return CircuitResults(\n            \
                 result = res.result,\n            \
                 context = nextCtx,\n            \
                 inputBytes = res.inputBytes,\n            \
                 outputBytes = res.outputBytes,\n        \
             )\n    \
         }}",
        n = c.name,
        args_decl = args_decl,
        args_payload = args_payload,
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
        let n = &f.name;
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
         class {cap}Handle(val contract: Contract) : AutoCloseable {{\n    \
             val address: String get() = contract.address\n    \
             val name: String get() = contract.name\n\n    \
             fun asAccount(name: String): {cap}Handle = {cap}Handle(contract.asAccount(name))\n\n    \
             suspend fun state(): Map<String, Any?> = contract.state()\n    \
             suspend fun privateState(): Any? = contract.privateState()\n    \
             suspend fun publicState(): ByteArray = contract.publicState()\n"
    )
    .map_err(render_err)?;

    for c in &model.circuits {
        let args_decl: String = c
            .arguments
            .iter()
            .map(|a| format!("{}: {}", a.name, descriptor_kt(&a.arg_type)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut rv_items = Vec::with_capacity(c.arguments.len());
        for a in c.arguments {
            rv_items.push(arg_conv_kt(a, &a.name)?);
        }
        let call_args = if rv_items.is_empty() {
            String::new()
        } else {
            format!(", {}", rv_items.join(", "))
        };
        let n_pas = pascal_case(c.name);
        let (ret_ty, call_expr) = kt_return_decode(c.name, c.result_type, &call_args);
        writeln!(
            s,
            "    suspend fun {n}({args_decl}): {ret_ty} = {call_expr}\n    \
             suspend fun {n}Tx({args_decl}): Receipt = contract.tx(\"{n}\"{call_args})\n    \
             suspend fun prove{n_pas}({args_decl}): ByteArray = contract.prove(\"{n}\"{call_args})\n",
            n = c.name,
        )
        .map_err(render_err)?;
    }

    for (_, f) in model.exported_ledger() {
        let f_pas = pascal_case(&f.name);
        match &f.storage {
            Storage::Counter => {
                writeln!(
                    s,
                    "    suspend fun read{f_pas}(): Long = contract.readLong(\"{n}\")",
                    n = f.name,
                )
                .map_err(render_err)?;
            }
            Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. } => {
                writeln!(
                    s,
                    "    suspend fun read{f_pas}(): Any? = contract.read(\"{n}\")\n    \
                     suspend fun {n}MerklePath(leaf: ByteArray, index: ULong? = null): RuntimeValue? =\n        \
                         contract.merklePath(\"{n}\", leaf, index)",
                    n = f.name,
                )
                .map_err(render_err)?;
            }
            _ => {
                writeln!(
                    s,
                    "    suspend fun read{f_pas}(): Any? = contract.read(\"{n}\")",
                    n = f.name,
                )
                .map_err(render_err)?;
            }
        }
    }

    writeln!(s, "\n    override fun close() = contract.close()\n}}\n").map_err(render_err)
}

fn kt_return_decode(
    circuit_name: &str,
    result_type: &TypeDescriptor,
    call_args: &str,
) -> (String, String) {
    match result_type {
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            kt_return_decode(circuit_name, of, call_args)
        }
        TypeDescriptor::Tuple { types } if types.is_empty() => (
            "Unit".to_owned(),
            format!("run {{ contract.call(\"{circuit_name}\"{call_args}); Unit }}"),
        ),
        TypeDescriptor::Boolean => (
            "Boolean".to_owned(),
            format!("contract.call(\"{circuit_name}\"{call_args}) as Boolean"),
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
            format!("contract.call(\"{circuit_name}\"{call_args}) as ByteArray"),
        ),
        TypeDescriptor::Opaque { ts_type } if ts_type == "Uint8Array" => (
            "ByteArray".to_owned(),
            format!("contract.call(\"{circuit_name}\"{call_args}) as ByteArray"),
        ),
        TypeDescriptor::Opaque { ts_type } if ts_type == "string" => (
            "String".to_owned(),
            format!("contract.call(\"{circuit_name}\"{call_args}) as String"),
        ),
        TypeDescriptor::Counter | TypeDescriptor::Uint { .. } => (
            "java.math.BigInteger".to_owned(),
            format!("contract.call(\"{circuit_name}\"{call_args}) as java.math.BigInteger"),
        ),
        TypeDescriptor::Enum { name, .. } => (
            name.clone(),
            format!("{name}.valueOf(contract.call(\"{circuit_name}\"{call_args}) as String)"),
        ),
        _ => (
            "Any?".to_owned(),
            format!("contract.call(\"{circuit_name}\"{call_args})"),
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
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                "Unit".into()
            } else {
                format!(
                    "Triple<{}>",
                    types
                        .iter()
                        .map(descriptor_kt)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeDescriptor::Struct { name, .. }
        | TypeDescriptor::Enum { name, .. }
        | TypeDescriptor::Alias { name, .. } => name.clone(),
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
            let _ = writeln!(out, "data class {name}(");
            for f in elements {
                let _ = writeln!(out, "    val {}: {},", f.name, descriptor_kt(&f.field_type));
            }
            if crate::is_oz_either_struct(name, elements) {
                let _ = writeln!(
                    out,
                    ") {{\n    companion object {{\n        \
                         fun coinPublicKey(bytes: ByteArray): {name} = {name}(\n            \
                             is_left = true,\n            \
                             left = ZswapCoinPublicKey(bytes),\n            \
                             right = ContractAddress(ByteArray(32)),\n        \
                         )\n\n        \
                         fun contract(bytes: ByteArray): {name} = {name}(\n            \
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
            let _ = writeln!(out, "fun {name}.toRuntimeValue(): RuntimeValue =");
            let _ = writeln!(out, "    RuntimeValue.Object(listOf(");
            for f in elements {
                // A field whose descriptor has no lowering cannot
                // appear in a value the FFI accepts; passing the field
                // through unchanged surfaces that at the Kotlin type
                // check rather than silently mis-encoding.
                let inner = value_conv(&f.field_type).map_or_else(
                    |_| format!("this.{}", f.name),
                    |c| conv_kt(&c, &format!("this.{}", f.name)),
                );
                let _ = writeln!(out, "        RuntimeValueEntry(\"{}\", {inner}),", f.name);
            }
            let _ = writeln!(out, "    ))\n");
        }
        TypeDescriptor::Enum { name, elements } => {
            let _ = writeln!(out, "enum class {name} {{");
            for v in elements {
                let _ = writeln!(out, "    {v},");
            }
            let _ = writeln!(out, "}}\n");
            // `encode_enum` resolves the variant by name, not ordinal.
            let _ = writeln!(
                out,
                "fun {name}.toRuntimeValue(): RuntimeValue = RuntimeValue.Str(this.name)\n"
            );
        }
        _ => {}
    }
}
