//! In-process Swift emitter — turns a [`TypedContractIR`] into a single
//! `<name>.swift` source file.

use std::fmt::Write as _;

use moonproof_codegen_core::{
    is_ascii_ident, to_camel, to_pascal, value_conv, BindingModel, CircuitModel, PayloadShape,
    TypedContractIR, ValueConv,
};
use moonproof_runtime_ir::ir::{Argument, Storage, TypeDescriptor};

use crate::{EmittedContract, RenderError};

const LANG: &str = "swift";

const SWIFT_KEYWORDS: &[&str] = &[
    "associatedtype",
    "class",
    "deinit",
    "enum",
    "extension",
    "fileprivate",
    "func",
    "import",
    "init",
    "inout",
    "internal",
    "let",
    "open",
    "operator",
    "private",
    "precedencegroup",
    "protocol",
    "public",
    "rethrows",
    "static",
    "struct",
    "subscript",
    "typealias",
    "var",
    "break",
    "case",
    "catch",
    "continue",
    "default",
    "defer",
    "do",
    "else",
    "fallthrough",
    "for",
    "guard",
    "if",
    "in",
    "repeat",
    "return",
    "throw",
    "switch",
    "where",
    "while",
    "Any",
    "Protocol",
    "Type",
    "as",
    "false",
    "is",
    "nil",
    "self",
    "Self",
    "super",
    "throws",
    "true",
    "try",
];

fn escape_swift_keyword(ident: &str) -> String {
    if matches!(ident, "self" | "Self") {
        format!("{ident}_")
    } else if SWIFT_KEYWORDS.contains(&ident) {
        format!("`{ident}`")
    } else {
        ident.to_owned()
    }
}

fn swift_stem(raw: &str) -> String {
    if is_ascii_ident(raw) {
        raw.to_owned()
    } else {
        to_camel(raw)
    }
}

fn swift_ident(raw: &str) -> String {
    escape_swift_keyword(&swift_stem(raw))
}

fn swift_param(raw: &str) -> String {
    let id = swift_ident(raw);
    if id == "ctx" {
        "ctx_".to_owned()
    } else {
        id
    }
}

pub(crate) fn swift_member_key(raw: &str) -> String {
    let base = to_camel(raw);
    if base == "_" {
        return base;
    }
    escape_swift_keyword(&base)
}

pub(crate) fn swift_param_key(raw: &str) -> String {
    let id = swift_member_key(raw);
    if id == "ctx" {
        "ctx_".to_owned()
    } else {
        id
    }
}

pub(crate) fn swift_type(raw: &str) -> String {
    let base = if is_ascii_ident(raw) {
        raw.to_owned()
    } else {
        to_pascal(raw)
    };
    if base == "_" {
        return base;
    }
    if SWIFT_KEYWORDS.contains(&base.as_str()) {
        format!("{base}_")
    } else {
        base
    }
}

fn swift_str(raw: &str) -> String {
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

/// Swift expression lowering `expr` (a host-typed value) into a
/// `RuntimeValue`. See [`moonproof_codegen_core::convert`].
fn conv_swift(conv: &ValueConv, expr: &str) -> Result<String, RenderError> {
    Ok(match conv {
        ValueConv::Identity => expr.to_owned(),
        ValueConv::Bool => format!("RuntimeValue.bool(value: {expr})"),
        ValueConv::Int => format!("RuntimeValue.int(value: String({expr}))"),
        ValueConv::Field | ValueConv::Bytes => format!("RuntimeValue.bytes(value: {expr})"),
        ValueConv::Str => format!("RuntimeValue.str(value: {expr})"),
        ValueConv::Struct { .. } | ValueConv::EnumName { .. } => {
            format!("{expr}.toRuntimeValue()")
        }
        ValueConv::Vector(inner) => format!(
            "RuntimeValue.array(items: {expr}.map {{ {} }})",
            conv_swift(inner, "$0")?
        ),
        ValueConv::Tuple(parts) => {
            let items: Vec<String> = parts
                .iter()
                .enumerate()
                .map(|(i, c)| conv_swift(c, &format!("{expr}.{i}")))
                .collect::<Result<Vec<_>, _>>()?;
            format!("RuntimeValue.array(items: [{}])", items.join(", "))
        }
        ValueConv::JubjubPoint | ValueConv::Curve25519Point => format!(
            "RuntimeValue.object(entries: [\
             RuntimeValueEntry(key: \"x\", value: RuntimeValue.bytes(value: {expr}.x)), \
             RuntimeValueEntry(key: \"y\", value: RuntimeValue.bytes(value: {expr}.y))])"
        ),
        ValueConv::Secp256k1Point | ValueConv::Secp256r1Point => format!(
            "RuntimeValue.object(entries: [\
             RuntimeValueEntry(key: \"x\", value: RuntimeValue.bytes(value: {expr}.x)), \
             RuntimeValueEntry(key: \"y\", value: RuntimeValue.bytes(value: {expr}.y)), \
             RuntimeValueEntry(key: \"identity\", value: RuntimeValue.bool(value: {expr}.identity))])"
        ),
        ValueConv::ContractAddress => format!(
            "RuntimeValue.object(entries: [\
             RuntimeValueEntry(key: \"bytes\", value: RuntimeValue.bytes(value: {expr}))])"
        ),
    })
}

fn arg_conv_swift(a: &Argument, expr: &str) -> Result<String, RenderError> {
    let conv = value_conv(&a.arg_type).map_err(|e| RenderError::new(LANG, e.to_string()))?;
    conv_swift(&conv, expr)
}

/// The single `RuntimeValue` an argument list lowers into.
fn payload_swift(
    payload: &PayloadShape<'_>,
    arguments: &[Argument],
    prefix: &str,
) -> Result<String, RenderError> {
    let arg_expr = |n: &str| -> String {
        if prefix.is_empty() {
            swift_param(n)
        } else {
            format!("{prefix}.{}", swift_ident(n))
        }
    };
    Ok(match payload {
        PayloadShape::Null => "RuntimeValue.null".to_owned(),
        PayloadShape::Single(n) => arg_conv_swift(argument_named(arguments, n)?, &arg_expr(n))?,
        PayloadShape::Array(names) => {
            let mut items = Vec::with_capacity(names.len());
            for n in names {
                items.push(arg_conv_swift(argument_named(arguments, n)?, &arg_expr(n))?);
            }
            format!("RuntimeValue.array(items: [{}])", items.join(", "))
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
    let model = BindingModel::build(typed).map_err(|e| RenderError::new(LANG, e.to_string()))?;
    let name = &model.meta.name;
    let cap = swift_type(&model.meta.pascal);

    let mut s = String::new();

    write_header(&mut s, &model)?;
    write_args_struct(&mut s, &model, &cap)?;
    write_ledger_struct(&mut s, &model, &cap)?;
    write_contract_class(&mut s, &model, &cap)?;
    write_nominals_extension(&mut s, &model, &cap)?;

    writeln!(
        s,
        "public final class {cap}Circuits {{\n    \
             let executable: IrExecutable\n    \
             init(executable: IrExecutable) {{ self.executable = executable }}"
    )
    .map_err(render_err)?;
    for c in &model.circuits {
        emit_circuit_dispatcher(&mut s, c, &cap)?;
    }
    writeln!(s, "}}\n").map_err(render_err)?;

    write_handle_class(&mut s, &model, &cap)?;

    Ok(EmittedContract {
        source: s,
        source_filename: format!("{name}.swift"),
        runtime_ir_cbor: Vec::new(),
        runtime_ir_filename: format!("{name}.runtime-ir.cbor"),
    })
}

fn write_header(s: &mut String, model: &BindingModel<'_>) -> Result<(), RenderError> {
    writeln!(
        s,
        "// AUTO-GENERATED by moonproof-codegen v{ver} from compactc {cv}\n\
         // language: {lv}, runtime: {rv}, schema: v{sv}\n\
         // Do not edit by hand. Re-run `moonproof codegen --lang swift`.",
        ver = env!("CARGO_PKG_VERSION"),
        cv = model.meta.compiler_version,
        lv = model.meta.language_version,
        rv = model.meta.runtime_version,
        sv = model.meta.schema_version,
    )
    .map_err(render_err)?;

    writeln!(s, "import Foundation\nimport Moonproof\n").map_err(render_err)
}

fn write_args_struct(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    if model.constructor.arguments.is_empty() {
        writeln!(
            s,
            "public struct {cap}Args {{\n    public init() {{}}\n}}\n"
        )
        .map_err(render_err)?;
    } else {
        writeln!(s, "public struct {cap}Args {{").map_err(render_err)?;
        for a in model.constructor.arguments {
            writeln!(
                s,
                "    public let {}: {}",
                swift_ident(&a.name),
                descriptor_swift_scoped(&a.arg_type, Some(cap))
            )
            .map_err(render_err)?;
        }
        let init_params: Vec<String> = model
            .constructor
            .arguments
            .iter()
            .map(|a| {
                format!(
                    "{}: {}",
                    swift_ident(&a.name),
                    descriptor_swift_scoped(&a.arg_type, Some(cap))
                )
            })
            .collect();
        writeln!(s, "\n    public init({}) {{", init_params.join(", ")).map_err(render_err)?;
        for a in model.constructor.arguments {
            let id = swift_ident(&a.name);
            writeln!(s, "        self.{id} = {id}").map_err(render_err)?;
        }
        writeln!(s, "    }}\n}}\n").map_err(render_err)?;
    }
    Ok(())
}

fn write_ledger_struct(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    let exported = model.exported_ledger();
    writeln!(s, "public struct {cap}Ledger {{").map_err(render_err)?;
    for (_, f) in &exported {
        let ty = ledger_field_swift(&f.storage);
        writeln!(s, "    public let {}: {}", swift_ident(&f.name), ty).map_err(render_err)?;
    }
    if exported.is_empty() {
        writeln!(s, "    public init() {{}}").map_err(render_err)?;
    } else {
        let init_params: Vec<String> = exported
            .iter()
            .map(|(_, f)| {
                format!(
                    "{}: {}",
                    swift_ident(&f.name),
                    ledger_field_swift(&f.storage)
                )
            })
            .collect();
        writeln!(s, "\n    public init({}) {{", init_params.join(", ")).map_err(render_err)?;
        for (_, f) in &exported {
            let id = swift_ident(&f.name);
            writeln!(s, "        self.{id} = {id}").map_err(render_err)?;
        }
        writeln!(s, "    }}").map_err(render_err)?;
    }
    writeln!(s, "}}\n").map_err(render_err)
}

fn write_contract_class(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    let name_lit = swift_str(&model.meta.name);
    let cbor_b64 = &model.meta.cbor_base64;
    let provable_list = model
        .meta
        .provable_circuits
        .iter()
        .map(|c| swift_str(c))
        .collect::<Vec<_>>()
        .join(", ");

    let ctor_args_decl = if model.constructor.arguments.is_empty() {
        String::new()
    } else {
        format!(", args: {cap}Args")
    };
    let ctor_args_payload = payload_swift(
        &model.constructor.payload,
        model.constructor.arguments,
        "args",
    )?;

    let exported_ledger = model.exported_ledger();
    let ledger_body = build_swift_ledger_body(&exported_ledger, cap)?;
    let handle_binding = if exported_ledger.is_empty() {
        "_"
    } else {
        "let handle"
    };

    let mut vk_lines = String::new();
    for (k, v) in &model.meta.verifier_key_digests {
        let _ = writeln!(vk_lines, "        {}: {},", swift_str(k), swift_str(v));
    }

    // Per-contract metadata lives as static lets on the class so
    // `Counter.contractName` / `Registry.contractName` disambiguate.
    writeln!(
        s,
        "public final class {cap} {{\n    \
             public static let contractName: String = {name_lit}\n    \
             public static let provableCircuits: [String] = [{provable_list}]\n    \
             public static let verifierKeyDigests: [String: String] = [\n{vk_lines}    \
             ]\n    \
             /// runtime-ir.cbor bytes, base64-encoded.\n    \
             public static let runtimeIrCborBase64: String = \"{cbor_b64}\"\n\n    \
             public let witnessesCallback: any Witnesses\n    \
             public let runtimeIrCborBytes: Data\n    \
             private let executable: IrExecutable\n    \
             private let ledgerSchemas: LedgerSchemasHandle\n    \
             public let circuits: {cap}Circuits\n\n    \
             public static func artifact() throws -> Artifact {{\n        \
                 try artifactFromBase64(name: Self.contractName, base64: Self.runtimeIrCborBase64)\n    \
             }}\n\n    \
             public init(witnesses: any Witnesses) throws {{\n        \
                 self.witnessesCallback = witnesses\n        \
                 let bytes = try decodeEmbeddedIr(Self.runtimeIrCborBase64)\n        \
                 self.runtimeIrCborBytes = bytes\n        \
                 self.executable = try IrExecutable.fromCborSlice(cbor: bytes, witnesses: witnesses)\n        \
                 self.ledgerSchemas = self.executable.ledgerSchemas()\n        \
                 self.circuits = {cap}Circuits(executable: self.executable)\n    \
             }}\n\n    \
             public func initialState(ctx: ConstructorContext{ctor_args_decl}) async throws -> ConstructorResult {{\n        \
                 try await executable.runInitialize(ctx: ctx, args: {ctor_args_payload})\n    \
             }}\n\n    \
             public func ledger(_ state: Data) throws -> {cap}Ledger {{\n        \
                 {handle_binding} = try ContractStateHandle.fromBytesWithSchemas(bytes: state, schemas: ledgerSchemas)\n{ledger_body}    \
             }}\n"
    )
    .map_err(render_err)?;

    write_contract_deploy_join(
        s,
        cap,
        !model.constructor.arguments.is_empty(),
        &ctor_args_payload,
    )?;
    writeln!(s, "}}\n").map_err(render_err)
}

fn write_contract_deploy_join(
    s: &mut String,
    cap: &str,
    has_ctor_args: bool,
    ctor_args_payload: &str,
) -> Result<(), RenderError> {
    let typed_deploy_overload = if has_ctor_args {
        format!(
            "\n    /// Deploy this contract on `chain` using strongly-typed constructor arguments.\n    \
             public static func deploy(\n        \
                 on chain: Chain,\n        \
                 as account: String? = nil,\n        \
                 args: {cap}Args,\n        \
                 privateState: RuntimeValue? = nil,\n        \
                 witnesses: Witnesses? = nil\n    \
             ) async throws -> {cap}Handle {{\n        \
                 try await Self.deploy(\n            \
                     on: chain,\n            \
                     as: account,\n            \
                     args: {ctor_args_payload},\n            \
                     privateState: privateState,\n            \
                     witnesses: witnesses\n        \
                 )\n    \
             }}\n"
        )
    } else {
        String::new()
    };

    writeln!(
        s,
        "    /// Deploy this contract on `chain` and return a typed handle.\n    \
             public static func deploy(\n        \
                 on chain: Chain,\n        \
                 as account: String? = nil,\n        \
                 args: RuntimeValue? = nil,\n        \
                 privateState: RuntimeValue? = nil,\n        \
                 witnesses: Witnesses? = nil\n    \
             ) async throws -> {cap}Handle {{\n        \
                 let contract = try await chain.deploy(\n            \
                     try Self.artifact(),\n            \
                     as: account,\n            \
                     args: args,\n            \
                     privateState: privateState,\n            \
                     witnesses: witnesses\n        \
                 )\n        \
                 return {cap}Handle(contract: contract)\n    \
             }}\n{typed_deploy_overload}\n    \
             /// Attach to an already-deployed instance on `chain`.\n    \
             public static func join(\n        \
                 on chain: Chain,\n        \
                 address: String,\n        \
                 privateState: RuntimeValue? = nil,\n        \
                 witnesses: Witnesses? = nil\n    \
             ) async throws -> {cap}Handle {{\n        \
                 let contract = try await chain.join(\n            \
                     try Self.artifact(),\n            \
                     address: address,\n            \
                     privateState: privateState,\n            \
                     witnesses: witnesses\n        \
                 )\n        \
                 return {cap}Handle(contract: contract)\n    \
             }}"
    )
    .map_err(render_err)
}

fn write_nominals_extension(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    if model.nominals.is_empty() {
        return Ok(());
    }
    let mut decls = String::new();
    for desc in &model.nominals {
        render_nominal(desc, cap, &mut decls);
    }
    if decls.is_empty() {
        return Ok(());
    }
    writeln!(s, "public extension {cap} {{\n{decls}}}\n").map_err(render_err)
}

fn emit_circuit_dispatcher(
    s: &mut String,
    c: &CircuitModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    let args_decl = if c.arguments.is_empty() {
        String::new()
    } else {
        let parts: Vec<String> = c
            .arguments
            .iter()
            .map(|a| {
                format!(
                    "{}: {}",
                    swift_param(&a.name),
                    descriptor_swift_scoped(&a.arg_type, Some(cap))
                )
            })
            .collect();
        format!(", {}", parts.join(", "))
    };
    let args_payload = payload_swift(&c.payload, c.arguments, "")?;
    let method = swift_ident(c.name);
    let raw_lit = swift_str(c.name);
    writeln!(
        s,
        "    public func {method}(ctx: CircuitContext{args_decl}) async throws -> CircuitResults {{\n        \
             try await executable.runCircuit({raw_lit}, ctx: ctx, args: {args_payload})\n    \
         }}",
    )
    .map_err(render_err)?;
    Ok(())
}

fn build_swift_ledger_body(
    ledger: &[(usize, &moonproof_runtime_ir::ir::LedgerField)],
    cap: &str,
) -> Result<String, RenderError> {
    let mut body = String::new();
    if ledger.is_empty() {
        writeln!(body, "        return {cap}Ledger()").map_err(render_err)?;
        return Ok(body);
    }
    writeln!(body, "        return try {cap}Ledger(").map_err(render_err)?;
    let total = ledger.len();
    for (pos, &(idx, f)) in ledger.iter().enumerate() {
        let trailing = if pos + 1 == total { "" } else { "," };
        let n = swift_ident(&f.name);
        let line = match &f.storage {
            Storage::Counter => format!(
                "            {n}: UInt64(handle.readCounterField(index: UInt32({idx})))!{trailing}"
            ),
            Storage::Cell { .. } => format!(
                "            {n}: handle.readCellField(index: UInt32({idx})){trailing}"
            ),
            Storage::Map { .. } => format!(
                "            {n}: handle.readMapField(index: UInt32({idx})){trailing}"
            ),
            Storage::Set { .. } => format!(
                "            {n}: handle.readSetField(index: UInt32({idx})){trailing}"
            ),
            Storage::List { .. } => format!(
                "            {n}: handle.readListField(index: UInt32({idx})){trailing}"
            ),
            Storage::MerkleTree { .. } => format!(
                "            {n}: handle.readMerkleTreeField(index: UInt32({idx})){trailing}"
            ),
            Storage::HistoricMerkleTree { .. } => format!(
                "            {n}: handle.readHistoricMerkleTreeField(index: UInt32({idx})){trailing}"
            ),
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
        "/// Typed handle to a deployed or joined `{cap}` contract on a `Chain`.\n\
         public final class {cap}Handle: MoonproofContractHandle {{\n    \
             public func asAccount(_ name: String) throws -> {cap}Handle {{\n        \
                 {cap}Handle(contract: try contract.asAccount(name: name))\n    \
             }}\n"
    )
    .map_err(render_err)?;

    for c in &model.circuits {
        let args_decl: String = c
            .arguments
            .iter()
            .map(|a| {
                format!(
                    "{}: {}",
                    swift_param(&a.name),
                    descriptor_swift_scoped(&a.arg_type, Some(cap))
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut rv_items = Vec::with_capacity(c.arguments.len());
        for a in c.arguments {
            rv_items.push(arg_conv_swift(a, &swift_param(&a.name))?);
        }
        let rv_arr = format!("[{}]", rv_items.join(", "));
        let (ret_sig, call_body) = emit_swift_return_decode(cap, c.name, c.result_type, &rv_arr);
        let method = swift_ident(c.name);
        let stem = swift_stem(c.name);
        let n_pas = to_pascal(c.name);
        let raw_lit = swift_str(c.name);
        writeln!(
            s,
            "    public func {method}({args_decl}) async throws{ret_sig} {{\n{call_body}    }}\n\n    \
             public func {stem}Tx({args_decl}) async throws -> Receipt {{\n        \
                 try await contract.tx(circuit: {raw_lit}, args: {rv_arr})\n    \
             }}\n\n    \
             public func prove{n_pas}({args_decl}) async throws -> Data {{\n        \
                 try await contract.prove(circuit: {raw_lit}, args: {rv_arr})\n    \
             }}\n",
        )
        .map_err(render_err)?;
    }

    for (_, f) in model.exported_ledger() {
        let f_pas = to_pascal(&f.name);
        let f_stem = swift_stem(&f.name);
        let raw_lit = swift_str(&f.name);
        match &f.storage {
            Storage::Counter => {
                writeln!(
                    s,
                    "    public func read{f_pas}() async throws -> Int64 {{\n        \
                         try await contract.readInt64({raw_lit})\n    \
                     }}\n",
                )
                .map_err(render_err)?;
            }
            Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. } => {
                writeln!(
                    s,
                    "    public func read{f_pas}() async throws -> RuntimeValue {{\n        \
                         try await contract.read(field: {raw_lit})\n    \
                     }}\n\n    \
                     public func {f_stem}MerklePath(leaf: Data, index: UInt64? = nil) async throws -> RuntimeValue? {{\n        \
                         try await contract.merklePath(field: {raw_lit}, leaf: .bytes(value: leaf), index: index)\n    \
                     }}\n",
                )
                .map_err(render_err)?;
            }
            _ => {
                writeln!(
                    s,
                    "    public func read{f_pas}() async throws -> RuntimeValue {{\n        \
                         try await contract.read(field: {raw_lit})\n    \
                     }}\n",
                )
                .map_err(render_err)?;
            }
        }
    }

    writeln!(s, "}}\n").map_err(render_err)
}

/// Render the Swift return type signature (including leading ` -> ...`, or
/// empty string for `Void`) and method body decoding the `RuntimeValue`
/// returned by `contract.call(...)`.
fn emit_swift_return_decode(
    cap: &str,
    circuit_name: &str,
    result_type: &TypeDescriptor,
    rv_arr: &str,
) -> (String, String) {
    let raw_lit = swift_str(circuit_name);
    match result_type {
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            emit_swift_return_decode(cap, circuit_name, of, rv_arr)
        }
        TypeDescriptor::Tuple { types } if types.is_empty() => (
            String::new(),
            format!("        try await contract.callVoid({raw_lit}, args: {rv_arr})\n"),
        ),
        TypeDescriptor::Boolean => (
            " -> Bool".to_owned(),
            format!("        try await contract.callBool({cap}.contractName, circuit: {raw_lit}, args: {rv_arr})\n"),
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
            " -> Data".to_owned(),
            format!("        try await contract.callData({cap}.contractName, circuit: {raw_lit}, args: {rv_arr})\n"),
        ),
        TypeDescriptor::Opaque { ts_type } if ts_type == "Uint8Array" => (
            " -> Data".to_owned(),
            format!("        try await contract.callData({cap}.contractName, circuit: {raw_lit}, args: {rv_arr})\n"),
        ),
        TypeDescriptor::Opaque { ts_type } if ts_type == "string" => (
            " -> String".to_owned(),
            format!("        try await contract.callString({cap}.contractName, circuit: {raw_lit}, args: {rv_arr})\n"),
        ),
        TypeDescriptor::Counter => (
            " -> UInt64".to_owned(),
            format!("        try await contract.callUInt({cap}.contractName, circuit: {raw_lit}, args: {rv_arr}, as: UInt64.self)\n"),
        ),
        TypeDescriptor::Uint { maxval, .. } => {
            let swift_ty = moonproof_codegen_core::host_leaves("swift").uint_for(maxval);
            if matches!(swift_ty, "UInt8" | "UInt16" | "UInt32" | "UInt64") {
                (
                    format!(" -> {swift_ty}"),
                    format!("        try await contract.callUInt({cap}.contractName, circuit: {raw_lit}, args: {rv_arr}, as: {swift_ty}.self)\n"),
                )
            } else {
                (
                    " -> RuntimeValue".to_owned(),
                    format!("        try await contract.call(circuit: {raw_lit}, args: {rv_arr})\n"),
                )
            }
        }
        TypeDescriptor::Enum { name, .. } => {
            let ty = format!("{cap}.{}", swift_type(name));
            (
                format!(" -> {ty}"),
                format!("        try await contract.callEnum({cap}.contractName, circuit: {raw_lit}, args: {rv_arr}, as: {ty}.self)\n"),
            )
        }
        _ => (
            " -> RuntimeValue".to_owned(),
            format!("        try await contract.call(circuit: {raw_lit}, args: {rv_arr})\n"),
        ),
    }
}

fn ledger_field_swift(storage: &Storage) -> String {
    match storage {
        Storage::Counter => "UInt64".into(),
        Storage::Cell { .. } => "RuntimeValue".into(),
        Storage::Map { .. } => "[MapEntry]".into(),
        Storage::Set { .. } | Storage::List { .. } => "[RuntimeValue]".into(),
        Storage::MerkleTree { .. } => "MerkleTreeSnapshot".into(),
        Storage::HistoricMerkleTree { .. } => "HistoricMerkleTreeSnapshot".into(),
    }
}

#[allow(dead_code)]
pub(crate) fn descriptor_swift(d: &TypeDescriptor) -> String {
    descriptor_swift_scoped(d, None)
}

fn descriptor_swift_scoped(d: &TypeDescriptor, scope: Option<&str>) -> String {
    let leaves = moonproof_codegen_core::host_leaves("swift");
    match d {
        TypeDescriptor::Boolean => leaves.boolean.clone(),
        TypeDescriptor::Field
        | TypeDescriptor::JubjubScalar
        | TypeDescriptor::Secp256k1Base
        | TypeDescriptor::Secp256k1Scalar
        | TypeDescriptor::Secp256r1Base
        | TypeDescriptor::Secp256r1Scalar
        | TypeDescriptor::Curve25519Base
        | TypeDescriptor::Curve25519Scalar => leaves.field.clone(),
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
        TypeDescriptor::Vector { elt_type, .. } => {
            format!("[{}]", descriptor_swift_scoped(elt_type, scope))
        }
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                "()".into()
            } else {
                format!(
                    "({})",
                    types
                        .iter()
                        .map(|t| descriptor_swift_scoped(t, scope))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeDescriptor::Struct { name, .. }
        | TypeDescriptor::Enum { name, .. }
        | TypeDescriptor::Alias { name, .. } => {
            let ty = swift_type(name);
            match scope {
                Some(cap) => format!("{cap}.{ty}"),
                None => ty,
            }
        }
        TypeDescriptor::Contract { .. } => leaves.contract.clone(),
        TypeDescriptor::Unknown => leaves.unknown.clone(),
        TypeDescriptor::Cell { of } => descriptor_swift_scoped(of, scope),
        TypeDescriptor::Counter => leaves.counter.clone(),
        TypeDescriptor::Map { key, value } => {
            format!(
                "[{}: {}]",
                descriptor_swift_scoped(key, scope),
                descriptor_swift_scoped(value, scope)
            )
        }
        TypeDescriptor::Set { of } => format!("Set<{}>", descriptor_swift_scoped(of, scope)),
        TypeDescriptor::List { of } => format!("[{}]", descriptor_swift_scoped(of, scope)),
        TypeDescriptor::MerkleTree { .. } | TypeDescriptor::HistoricMerkleTree { .. } => {
            "Any".into()
        }
    }
}

fn canonical_swift_struct(
    name: &str,
    elements: &[moonproof_runtime_ir::ir::StructField],
) -> Option<&'static str> {
    match (name, elements) {
        ("ZswapCoinPublicKey", [f])
            if f.name == "bytes"
                && matches!(f.field_type, TypeDescriptor::Bytes { length: 32 }) =>
        {
            Some("CompactZswapCoinPublicKey")
        }
        ("ContractAddress", [f])
            if f.name == "bytes"
                && matches!(f.field_type, TypeDescriptor::Bytes { length: 32 }) =>
        {
            Some("CompactContractAddress")
        }
        ("UserAddress", [f])
            if f.name == "bytes"
                && matches!(f.field_type, TypeDescriptor::Bytes { length: 32 }) =>
        {
            Some("CompactUserAddress")
        }
        ("MerkleTreeDigest", [f])
            if f.name == "field" && matches!(f.field_type, TypeDescriptor::Field) =>
        {
            Some("CompactMerkleTreeDigest")
        }
        ("MerkleTreePathEntry", [f0, f1])
            if f0.name == "sibling"
                && matches!(
                    &f0.field_type,
                    TypeDescriptor::Struct { name, .. } if name == "MerkleTreeDigest"
                )
                && f1.name == "goes_left"
                && matches!(f1.field_type, TypeDescriptor::Boolean) =>
        {
            Some("CompactMerkleTreePathEntry")
        }
        _ if crate::is_oz_either_struct(name, elements) => Some("CompactEither"),
        _ => None,
    }
}

/// Render one nominal type inside `public extension <Cap>`.
/// Collection order / dedup / recursion is the model's job ([`BindingModel::nominals`]).
fn render_nominal(d: &TypeDescriptor, cap: &str, out: &mut String) {
    match d {
        TypeDescriptor::Struct { name, elements } => {
            let ty = swift_type(name);
            if let Some(shared) = canonical_swift_struct(name, elements) {
                let _ = writeln!(out, "    typealias {ty} = {shared}");
                return;
            }
            let _ = writeln!(out, "    struct {ty} {{");
            for f in elements {
                let _ = writeln!(
                    out,
                    "        public let {}: {}",
                    swift_ident(&f.name),
                    descriptor_swift_scoped(&f.field_type, Some(cap))
                );
            }
            let init_params: Vec<String> = elements
                .iter()
                .map(|f| {
                    format!(
                        "{}: {}",
                        swift_ident(&f.name),
                        descriptor_swift_scoped(&f.field_type, Some(cap))
                    )
                })
                .collect();
            let _ = writeln!(out, "\n        public init({}) {{", init_params.join(", "));
            for f in elements {
                let id = swift_ident(&f.name);
                let _ = writeln!(out, "            self.{id} = {id}");
            }
            let _ = writeln!(out, "        }}");
            let _ = writeln!(
                out,
                "\n        public func toRuntimeValue() -> RuntimeValue {{"
            );
            if elements.is_empty() {
                let _ = writeln!(
                    out,
                    "            RuntimeValue.object(entries: [])\n        }}"
                );
            } else {
                let _ = writeln!(out, "            RuntimeValue.object(entries: [");
                for f in elements {
                    let member = format!("self.{}", swift_ident(&f.name));
                    let inner = value_conv(&f.field_type)
                        .ok()
                        .and_then(|c| conv_swift(&c, &member).ok())
                        .unwrap_or_else(|| member.clone());
                    let _ = writeln!(
                        out,
                        "                RuntimeValueEntry(key: {}, value: {inner}),",
                        swift_str(&f.name)
                    );
                }
                let _ = writeln!(out, "            ])\n        }}");
            }
            let _ = writeln!(out, "    }}\n");
        }
        TypeDescriptor::Enum { name, elements } => {
            let ty = swift_type(name);
            let _ = writeln!(out, "    enum {ty}: String {{");
            for v in elements {
                let id = swift_ident(v);
                if id == *v {
                    let _ = writeln!(out, "        case {v}");
                } else {
                    let _ = writeln!(out, "        case {id} = {}", swift_str(v));
                }
            }
            let _ = writeln!(
                out,
                "\n        public func toRuntimeValue() -> RuntimeValue {{\n            \
                 RuntimeValue.str(value: self.rawValue)\n        }}"
            );
            let _ = writeln!(out, "    }}\n");
        }
        _ => {}
    }
}
