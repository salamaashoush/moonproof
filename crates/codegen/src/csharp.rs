//! In-process C# emitter — turns a [`TypedContractIR`] into a single
//! `<Name>.cs` source file. Targets the `NordSecurity` uniffi-bindgen-cs
//! output of `moonproof-ffi`.

use std::fmt::Write as _;

use moonproof_codegen_core::{
    to_camel, to_pascal, value_conv, BindingModel, CircuitModel, PayloadShape, TypedContractIR,
    ValueConv,
};
use moonproof_runtime_ir::ir::{Argument, Storage, TypeDescriptor};

use crate::{pascal_case, EmittedContract, RenderError};

const LANG: &str = "csharp";

fn escape_cs_keyword(ident: &str) -> String {
    const CS_KEYWORDS: &[&str] = &[
        "abstract",
        "as",
        "base",
        "bool",
        "break",
        "byte",
        "case",
        "catch",
        "char",
        "checked",
        "class",
        "const",
        "continue",
        "decimal",
        "default",
        "delegate",
        "do",
        "double",
        "else",
        "enum",
        "event",
        "explicit",
        "extern",
        "false",
        "finally",
        "fixed",
        "float",
        "for",
        "foreach",
        "goto",
        "if",
        "implicit",
        "in",
        "int",
        "interface",
        "internal",
        "is",
        "lock",
        "long",
        "namespace",
        "new",
        "null",
        "object",
        "operator",
        "out",
        "override",
        "params",
        "private",
        "protected",
        "public",
        "readonly",
        "ref",
        "return",
        "sbyte",
        "sealed",
        "short",
        "sizeof",
        "stackalloc",
        "static",
        "string",
        "struct",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "typeof",
        "uint",
        "ulong",
        "unchecked",
        "unsafe",
        "ushort",
        "using",
        "virtual",
        "void",
        "volatile",
        "while",
    ];
    if CS_KEYWORDS.contains(&ident) {
        format!("@{ident}")
    } else {
        ident.to_owned()
    }
}

pub(crate) fn cs_ident(raw: &str) -> String {
    to_pascal(raw)
}

pub(crate) fn cs_param(raw: &str) -> String {
    let base = to_camel(raw);
    if base == "_" {
        return base;
    }
    let id = escape_cs_keyword(&base);
    if id == "ctx" {
        "ctx_".to_owned()
    } else {
        id
    }
}

fn cs_str(raw: &str) -> String {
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

/// C# expression lowering `expr` (a host-typed value) into a
/// `RuntimeValue`. See [`moonproof_codegen_core::convert`].
fn conv_cs(conv: &ValueConv, expr: &str) -> String {
    match conv {
        ValueConv::Identity => expr.to_owned(),
        ValueConv::Bool => format!("new RuntimeValue.Bool({expr})"),
        ValueConv::Int => format!("new RuntimeValue.Int({expr}.ToString())"),
        ValueConv::Field | ValueConv::Bytes => format!("new RuntimeValue.Bytes({expr})"),
        ValueConv::Str => format!("new RuntimeValue.Str({expr})"),
        ValueConv::Struct { .. } | ValueConv::EnumName { .. } => {
            format!("{expr}.ToRuntimeValue()")
        }
        // `System.Array.ConvertAll` rather than LINQ so the emit needs
        // no `using System.Linq`.
        ValueConv::Vector(inner) => format!(
            "new RuntimeValue.Array(System.Array.ConvertAll({expr}, __e => {}))",
            conv_cs(inner, "__e")
        ),
        ValueConv::Tuple(parts) => {
            let items: Vec<String> = parts
                .iter()
                .enumerate()
                .map(|(i, c)| conv_cs(c, &format!("{expr}.Item{}", i + 1)))
                .collect();
            format!(
                "new RuntimeValue.Array(new RuntimeValue[] {{ {} }})",
                items.join(", ")
            )
        }
        ValueConv::JubjubPoint | ValueConv::Curve25519Point => format!(
            "new RuntimeValue.Object(new RuntimeValueEntry[] {{ \
             new RuntimeValueEntry(\"x\", new RuntimeValue.Bytes({expr}.X)), \
             new RuntimeValueEntry(\"y\", new RuntimeValue.Bytes({expr}.Y)) }})"
        ),
        ValueConv::Secp256k1Point | ValueConv::Secp256r1Point => format!(
            "new RuntimeValue.Object(new RuntimeValueEntry[] {{ \
             new RuntimeValueEntry(\"x\", new RuntimeValue.Bytes({expr}.X)), \
             new RuntimeValueEntry(\"y\", new RuntimeValue.Bytes({expr}.Y)), \
             new RuntimeValueEntry(\"identity\", new RuntimeValue.Bool({expr}.Identity)) }})"
        ),
        ValueConv::ContractAddress => format!(
            "new RuntimeValue.Object(new RuntimeValueEntry[] {{ \
             new RuntimeValueEntry(\"bytes\", new RuntimeValue.Bytes({expr})) }})"
        ),
    }
}

fn arg_conv_cs(a: &Argument, expr: &str) -> Result<String, RenderError> {
    let conv = value_conv(&a.arg_type).map_err(|e| RenderError::new(LANG, e.to_string()))?;
    Ok(conv_cs(&conv, expr))
}

/// The single `RuntimeValue` an argument list lowers into.
fn payload_cs(
    payload: &PayloadShape<'_>,
    arguments: &[Argument],
    prefix: &str,
) -> Result<String, RenderError> {
    // Constructor args arrive as fields on an `<Cap>Args` record, which
    // pascal-cases its members; circuit args arrive as camelCase parameters.
    let arg_expr = |n: &str| -> String {
        if prefix.is_empty() {
            cs_param(n)
        } else {
            format!("{prefix}.{}", to_pascal(n))
        }
    };
    Ok(match payload {
        PayloadShape::Null => "new RuntimeValue.Null()".to_owned(),
        PayloadShape::Single(n) => arg_conv_cs(argument_named(arguments, n)?, &arg_expr(n))?,
        PayloadShape::Array(names) => {
            let mut items = Vec::with_capacity(names.len());
            for n in names {
                items.push(arg_conv_cs(argument_named(arguments, n)?, &arg_expr(n))?);
            }
            format!(
                "new RuntimeValue.Array(new RuntimeValue[] {{ {} }})",
                items.join(", ")
            )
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
    // Project-scoped C# namespace: `<Project>.Contracts.<Cap>`.
    // `[project] name` in moonproof.toml drives the prefix so two
    // moonproof projects in the same assembly don't collide.
    let project_ns = if typed.project_name.is_empty() {
        "App".to_owned()
    } else {
        pascal_case(&typed.project_name)
    };
    let model = BindingModel::build(typed).map_err(|e| RenderError::new(LANG, e.to_string()))?;

    let mut s = String::new();

    write_preamble(&mut s, &model, &project_ns, &cap)?;

    let mut decls = String::new();
    for desc in &model.nominals {
        render_nominal(desc, &mut decls);
    }
    if !decls.is_empty() {
        s.push_str(&decls);
        s.push('\n');
    }

    write_args_record(&mut s, &model, &cap)?;
    write_ledger_class(&mut s, &model, &cap)?;
    write_contract_class(&mut s, &model, name, &cap)?;

    writeln!(
        s,
        "public sealed class {cap}Circuits {{\n    \
             private readonly IrExecutable _executable;\n    \
             public {cap}Circuits(IrExecutable executable) {{ _executable = executable; }}"
    )
    .map_err(render_err)?;
    for c in &model.circuits {
        emit_circuit_dispatcher(&mut s, c)?;
    }
    writeln!(s, "}}\n").map_err(render_err)?;

    write_handle_class(&mut s, &model, &cap)?;

    Ok(EmittedContract {
        source: s,
        source_filename: format!("{cap}.cs"),
        runtime_ir_cbor: Vec::new(),
        runtime_ir_filename: format!("{name}.mpir"),
    })
}

fn write_preamble(
    s: &mut String,
    model: &BindingModel<'_>,
    project_ns: &str,
    cap: &str,
) -> Result<(), RenderError> {
    writeln!(
        s,
        "// AUTO-GENERATED by moonproof-codegen v{ver} from compactc {cv}\n\
         // language: {lv}, runtime: {rv}, schema: v{sv}\n\
         // Do not edit by hand. Re-run `moonproof codegen --lang csharp`.",
        ver = env!("CARGO_PKG_VERSION"),
        cv = model.meta.compiler_version,
        lv = model.meta.language_version,
        rv = model.meta.runtime_version,
        sv = model.meta.schema_version,
    )
    .map_err(render_err)?;

    // Per-contract sub-namespace: `<Project>.Contracts.<Cap>` so
    // multiple contracts in the same project don't collide on
    // `Counter` / `Registry` / etc. types — and so multiple
    // moonproof projects in the same assembly stay isolated.
    writeln!(
        s,
        "using System;\nusing System.Collections.Generic;\nusing System.Threading.Tasks;\nusing Moonproof;\nusing uniffi.moonproof;\n\nnamespace {project_ns}.Contracts.{cap};\n"
    )
    .map_err(render_err)
}

fn write_args_record(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    let rv_expr = payload_cs(
        &model.constructor.payload,
        model.constructor.arguments,
        "this",
    )?;
    if model.constructor.arguments.is_empty() {
        writeln!(
            s,
            "public sealed record {cap}Args() {{\n    public RuntimeValue ToRuntimeValue() => {rv_expr};\n}}\n"
        )
        .map_err(render_err)?;
    } else {
        writeln!(s, "public sealed record {cap}Args(").map_err(render_err)?;
        let parts: Vec<String> = model
            .constructor
            .arguments
            .iter()
            .map(|a| format!("    {} {}", descriptor_cs(&a.arg_type), to_pascal(&a.name)))
            .collect();
        writeln!(
            s,
            "{}\n) {{\n    public RuntimeValue ToRuntimeValue() => {rv_expr};\n}}\n",
            parts.join(",\n")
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
    writeln!(s, "public sealed class {cap}Ledger {{").map_err(render_err)?;
    for (_, f) in model.exported_ledger() {
        let ty = ledger_field_cs(&f.storage);
        writeln!(
            s,
            "    public {ty} {} {{ get; init; }} = default!;",
            to_pascal(&f.name)
        )
        .map_err(render_err)?;
    }
    writeln!(s, "}}\n").map_err(render_err)
}

fn write_contract_class(
    s: &mut String,
    model: &BindingModel<'_>,
    name: &str,
    cap: &str,
) -> Result<(), RenderError> {
    let cbor_b64 = &model.meta.cbor_base64;
    let name_lit = cs_str(name);
    let provable_list = model
        .meta
        .provable_circuits
        .iter()
        .map(|c| cs_str(c))
        .collect::<Vec<_>>()
        .join(", ");

    let ctor_args_decl = if model.constructor.arguments.is_empty() {
        String::new()
    } else {
        format!(", {cap}Args args")
    };
    let ctor_args_payload = payload_cs(
        &model.constructor.payload,
        model.constructor.arguments,
        "args",
    )?;

    let exported_ledger = model.exported_ledger();
    let ledger_body = build_cs_ledger_body(&exported_ledger, cap)?;

    let mut vk_lines = String::new();
    for (k, v) in &model.meta.verifier_key_digests {
        let _ = writeln!(vk_lines, "        [{}] = {},", cs_str(k), cs_str(v));
    }

    // Per-contract metadata as static fields on the `<Cap>` class so
    // `Counter.ContractName` / `Registry.ContractName` disambiguate.
    writeln!(
        s,
        "public sealed class {cap} {{\n    \
             public const string ContractName = {name_lit};\n    \
             public static readonly IReadOnlyList<string> ProvableCircuits = new[] {{ {provable_list} }};\n    \
             public static readonly IReadOnlyDictionary<string, string> VerifierKeyDigests = new Dictionary<string, string>() {{\n{vk_lines}    \
             }};\n    \
             public const string MoonIrCborBase64 = \"{cbor_b64}\";\n\n    \
             public Witnesses WitnessesCallback {{ get; }}\n    \
             public byte[] MoonIrCborBytes {{ get; }}\n    \
             private readonly IrExecutable _executable;\n    \
             private readonly LedgerSchemasHandle _ledgerSchemas;\n    \
             public {cap}Circuits Circuits {{ get; }}\n\n    \
             public {cap}(Witnesses witnesses) {{\n        \
                 WitnessesCallback = witnesses;\n        \
                 MoonIrCborBytes = Convert.FromBase64String(MoonIrCborBase64);\n        \
                 _executable = IrExecutable.FromCborSlice(MoonIrCborBytes, witnesses);\n        \
                 _ledgerSchemas = _executable.LedgerSchemas();\n        \
                 Circuits = new {cap}Circuits(_executable);\n    \
             }}\n\n    \
             public Task<ConstructorResult> InitialState(ConstructorContext ctx{ctor_args_decl}) =>\n        \
                 _executable.RunInitializeAsync(ctx, {ctor_args_payload});\n\n    \
             public {cap}Ledger Ledger(byte[] state) {{\n        \
                 var handle = ContractStateHandle.FromBytesWithSchemas(state, _ledgerSchemas);\n{ledger_body}    \
             }}\n\n    \
             public static async Task<{cap}Handle> DeployAsync(\n        \
                 Chain chain,\n        \
                 DeployOptions? options = null,\n        \
                 Witnesses? witnesses = null\n    \
             ) {{\n        \
                 var contract = options is null && witnesses is null\n            \
                     ? await chain.Deploy(ContractName)\n            \
                     : await chain.DeployWith(ContractName, options ?? new DeployOptions(null, null, null), witnesses);\n        \
                 return new {cap}Handle(contract);\n    \
             }}\n\n    \
             public static Task<{cap}Handle> DeployAsync(\n        \
                 Chain chain,\n        \
                 {cap}Args args,\n        \
                 string? account = null,\n        \
                 RuntimeValue? privateState = null,\n        \
                 Witnesses? witnesses = null\n    \
             ) => DeployAsync(\n        \
                 chain,\n        \
                 new DeployOptions(account, args.ToRuntimeValue(), privateState),\n        \
                 witnesses\n    \
             );\n\n    \
             public static async Task<{cap}Handle> JoinAsync(\n        \
                 Chain chain,\n        \
                 string address,\n        \
                 RuntimeValue? privateState = null,\n        \
                 Witnesses? witnesses = null\n    \
             ) {{\n        \
                 var contract = privateState is null && witnesses is null\n            \
                     ? await chain.Join(ContractName, address)\n            \
                     : await chain.JoinWith(ContractName, address, privateState, witnesses);\n        \
                 return new {cap}Handle(contract);\n    \
             }}\n\
         }}\n\n",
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
            .map(|a| format!("{} {}", descriptor_cs(&a.arg_type), cs_param(&a.name)))
            .collect();
        format!(", {}", parts.join(", "))
    };
    let args_payload = payload_cs(&c.payload, c.arguments, "")?;
    let n_pas = to_pascal(c.name);
    let raw_lit = cs_str(c.name);
    writeln!(
        s,
        "    public Task<CircuitResults> {n_pas}(CircuitContext ctx{args_decl}) =>\n        \
             _executable.RunCircuitAsync({raw_lit}, ctx, {args_payload});",
    )
    .map_err(render_err)?;
    Ok(())
}

fn build_cs_ledger_body(
    ledger: &[(usize, &moonproof_runtime_ir::ir::LedgerField)],
    cap: &str,
) -> Result<String, RenderError> {
    let mut body = String::new();
    if ledger.is_empty() {
        writeln!(body, "        return new {cap}Ledger();").map_err(render_err)?;
        return Ok(body);
    }
    writeln!(body, "        return new {cap}Ledger {{").map_err(render_err)?;
    for &(idx, f) in ledger {
        let n_pas = to_pascal(&f.name);
        let line = match &f.storage {
            // Counter is u128 on the Rust side; the FFI marshals it
            // as a decimal string. Parse into BigInteger so the typed
            // surface is full-range.
            Storage::Counter => {
                format!("            {n_pas} = ulong.Parse(handle.ReadCounterField({idx}u)),")
            }
            Storage::Cell { .. } => format!("            {n_pas} = handle.ReadCellField({idx}u),"),
            Storage::Map { .. } => {
                format!("            {n_pas} = new List<MapEntry>(handle.ReadMapField({idx}u)),")
            }
            Storage::Set { .. } => format!(
                "            {n_pas} = new List<RuntimeValue>(handle.ReadSetField({idx}u)),"
            ),
            Storage::List { .. } => format!(
                "            {n_pas} = new List<RuntimeValue>(handle.ReadListField({idx}u)),"
            ),
            Storage::MerkleTree { .. } => {
                format!("            {n_pas} = handle.ReadMerkleTreeField({idx}u),")
            }
            Storage::HistoricMerkleTree { .. } => {
                format!("            {n_pas} = handle.ReadHistoricMerkleTreeField({idx}u),")
            }
        };
        writeln!(body, "{line}").map_err(render_err)?;
    }
    writeln!(body, "        }};").map_err(render_err)?;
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
        "public sealed class {cap}Handle : ContractHandleBase {{\n    \
             public {cap}Handle(Contract contract) : base(contract) {{}}\n\n    \
             public {cap}Handle AsAccount(string name) => new {cap}Handle(Contract.AsAccount(name));\n"
    )
    .map_err(render_err)?;

    for c in &model.circuits {
        let n_pas = to_pascal(c.name);
        let raw_lit = cs_str(c.name);
        let args_decl: String = c
            .arguments
            .iter()
            .map(|a| format!("{} {}", descriptor_cs(&a.arg_type), cs_param(&a.name)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut rv_items = Vec::with_capacity(c.arguments.len());
        for a in c.arguments {
            rv_items.push(arg_conv_cs(a, &cs_param(&a.name))?);
        }
        let rv_arr = if rv_items.is_empty() {
            "System.Array.Empty<RuntimeValue>()".to_owned()
        } else {
            format!("new RuntimeValue[] {{ {} }}", rv_items.join(", "))
        };
        writeln!(
            s,
            "    public Task<RuntimeValue> {n_pas}Async({args_decl}) =>\n        \
                 Contract.Call({raw_lit}, {rv_arr});\n\n    \
             public Task<Receipt> {n_pas}TxAsync({args_decl}) =>\n        \
                 Contract.Tx({raw_lit}, {rv_arr});\n\n    \
             public Task<byte[]> Prove{n_pas}Async({args_decl}) =>\n        \
                 Contract.Prove({raw_lit}, {rv_arr});\n",
        )
        .map_err(render_err)?;
    }

    for (_, f) in model.exported_ledger() {
        let f_pas = to_pascal(&f.name);
        let raw_lit = cs_str(&f.name);
        match &f.storage {
            Storage::Counter => {
                writeln!(
                    s,
                    "    public async Task<ulong> Read{f_pas}Async() =>\n        \
                         ulong.Parse(((RuntimeValue.Int)(await Contract.Read({raw_lit}))).Value);\n",
                )
                .map_err(render_err)?;
            }
            Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. } => {
                writeln!(
                    s,
                    "    public Task<RuntimeValue> Read{f_pas}Async() =>\n        \
                         Contract.Read({raw_lit});\n\n    \
                     public Task<RuntimeValue?> {f_pas}MerklePathAsync(byte[] leaf, ulong? index = null) =>\n        \
                         Contract.MerklePath({raw_lit}, new RuntimeValue.Bytes(leaf), index);\n",
                )
                .map_err(render_err)?;
            }
            _ => {
                writeln!(
                    s,
                    "    public Task<RuntimeValue> Read{f_pas}Async() =>\n        \
                         Contract.Read({raw_lit});\n",
                )
                .map_err(render_err)?;
            }
        }
    }

    writeln!(s, "}}\n").map_err(render_err)
}

fn ledger_field_cs(storage: &Storage) -> String {
    // Map ledger field types to the runtime-ffi typed records exposed
    // through the NordSecurity uniffi-bindgen-cs output.
    match storage {
        Storage::Counter => "ulong".into(),
        Storage::Cell { .. } => "RuntimeValue".into(),
        Storage::Map { .. } => "List<MapEntry>".into(),
        Storage::Set { .. } | Storage::List { .. } => "List<RuntimeValue>".into(),
        Storage::MerkleTree { .. } => "MerkleTreeSnapshot".into(),
        Storage::HistoricMerkleTree { .. } => "HistoricMerkleTreeSnapshot".into(),
    }
}

pub(crate) fn descriptor_cs(d: &TypeDescriptor) -> String {
    let leaves = moonproof_codegen_core::host_leaves("csharp");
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
        TypeDescriptor::Vector { elt_type, .. } => format!("{}[]", descriptor_cs(elt_type)),
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                "object".into()
            } else {
                format!(
                    "({})",
                    types
                        .iter()
                        .map(descriptor_cs)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeDescriptor::Struct { name, .. }
        | TypeDescriptor::Enum { name, .. }
        | TypeDescriptor::Alias { name, .. } => to_pascal(name),
        TypeDescriptor::Contract { .. } => leaves.contract.clone(),
        TypeDescriptor::Unknown => leaves.unknown.clone(),
        TypeDescriptor::Cell { of } => descriptor_cs(of),
        TypeDescriptor::Counter => leaves.counter.clone(),
        TypeDescriptor::Map { key, value } => {
            format!(
                "Dictionary<{}, {}>",
                descriptor_cs(key),
                descriptor_cs(value)
            )
        }
        TypeDescriptor::Set { of } => format!("HashSet<{}>", descriptor_cs(of)),
        TypeDescriptor::List { of } => format!("List<{}>", descriptor_cs(of)),
        TypeDescriptor::MerkleTree { .. } | TypeDescriptor::HistoricMerkleTree { .. } => {
            "object".into()
        }
    }
}

/// Render one nominal type. Collection order / dedup / recursion is
/// the model's job ([`BindingModel::nominals`]).
fn render_nominal(d: &TypeDescriptor, out: &mut String) {
    match d {
        TypeDescriptor::Struct { name, elements } => {
            let ty = to_pascal(name);
            if elements.is_empty() {
                let _ = writeln!(out, "public sealed record {ty}() {{");
            } else {
                let parts: Vec<String> = elements
                    .iter()
                    .map(|f| {
                        format!(
                            "    {} {}",
                            descriptor_cs(&f.field_type),
                            to_pascal(&f.name)
                        )
                    })
                    .collect();
                let _ = writeln!(out, "public sealed record {ty}(");
                let _ = writeln!(out, "{}\n) {{", parts.join(",\n"));
            }
            // Object keys are the descriptor's field names, not the
            // pascal-cased C# members — `encode_struct` looks each one
            // up by the name the IR declares.
            let _ = writeln!(out, "    public RuntimeValue ToRuntimeValue() =>");
            let _ = writeln!(
                out,
                "        new RuntimeValue.Object(new RuntimeValueEntry[] {{"
            );
            for f in elements {
                let member = format!("this.{}", to_pascal(&f.name));
                let inner = value_conv(&f.field_type)
                    .map_or_else(|_| member.clone(), |c| conv_cs(&c, &member));
                let _ = writeln!(
                    out,
                    "            new RuntimeValueEntry({}, {inner}),",
                    cs_str(&f.name)
                );
            }
            let _ = writeln!(out, "        }});");
            if crate::is_oz_either_struct(name, elements) {
                let _ = writeln!(
                    out,
                    "\n    public static {ty} CoinPublicKey(byte[] bytes) =>\n        \
                         new(true, new ZswapCoinPublicKey(bytes), new ContractAddress(new byte[32]));\n\n    \
                     public static {ty} Contract(byte[] bytes) =>\n        \
                         new(false, new ZswapCoinPublicKey(new byte[32]), new ContractAddress(bytes));"
                );
            }
            let _ = writeln!(out, "}}\n");
        }
        TypeDescriptor::Enum { name, elements } => {
            let ty = to_pascal(name);
            let needs_wire = elements.iter().any(|v| to_pascal(v) != *v);
            let _ = writeln!(out, "public enum {ty} {{");
            for v in elements {
                let _ = writeln!(out, "    {},", to_pascal(v));
            }
            let _ = writeln!(out, "}}\n");
            // C# enums cannot carry members, so the lowering is an
            // extension. `encode_enum` resolves by wire variant name.
            let _ = writeln!(out, "public static class {ty}RuntimeValueExt {{");
            if needs_wire {
                let _ = writeln!(
                    out,
                    "    public static RuntimeValue ToRuntimeValue(this {ty} self) =>"
                );
                let _ = writeln!(out, "        new RuntimeValue.Str(self switch {{");
                for v in elements {
                    let _ = writeln!(out, "            {ty}.{} => {},", to_pascal(v), cs_str(v));
                }
                let _ = writeln!(out, "            _ => self.ToString(),");
                let _ = writeln!(out, "        }});\n}}\n");
            } else {
                let _ = writeln!(
                    out,
                    "    public static RuntimeValue ToRuntimeValue(this {ty} self) =>\n        \
                     new RuntimeValue.Str(self.ToString());\n}}\n"
                );
            }
        }
        _ => {}
    }
}
