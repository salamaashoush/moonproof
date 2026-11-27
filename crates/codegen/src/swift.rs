//! In-process Swift emitter — turns a [`TypedContractIR`] into a single
//! `<name>.swift` source file.

use std::fmt::Write as _;

use moonproof_codegen_core::{
    value_conv, BindingModel, CircuitModel, PayloadShape, TypedContractIR, ValueConv,
};
use moonproof_runtime_ir::ir::{Argument, Storage, TypeDescriptor};

use crate::{EmittedContract, RenderError};

const LANG: &str = "swift";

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
            n.to_owned()
        } else {
            format!("{prefix}.{n}")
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
    let cap = &model.meta.pascal;

    let mut s = String::new();

    write_header(&mut s, &model)?;

    let mut decls = String::new();
    for desc in &model.nominals {
        render_nominal(desc, &mut decls);
    }
    if !decls.is_empty() {
        s.push_str(&decls);
        s.push('\n');
    }

    write_args_struct(&mut s, &model)?;
    write_context_structs(&mut s)?;
    write_ledger_struct(&mut s, &model)?;
    write_contract_class(&mut s, &model)?;

    writeln!(
        s,
        "public final class {cap}Circuits {{\n    \
             let executable: IrExecutable\n    \
             init(executable: IrExecutable) {{ self.executable = executable }}"
    )
    .map_err(render_err)?;
    for c in &model.circuits {
        emit_circuit_dispatcher(&mut s, c)?;
    }
    writeln!(s, "}}\n").map_err(render_err)?;

    write_handle_class(&mut s, &model)?;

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

fn write_args_struct(s: &mut String, model: &BindingModel<'_>) -> Result<(), RenderError> {
    let cap = &model.meta.pascal;
    if model.constructor.arguments.is_empty() {
        writeln!(s, "public struct {cap}Args {{}}\n").map_err(render_err)?;
    } else {
        writeln!(s, "public struct {cap}Args {{").map_err(render_err)?;
        for a in model.constructor.arguments {
            writeln!(
                s,
                "    public let {}: {}",
                a.name,
                descriptor_swift(&a.arg_type)
            )
            .map_err(render_err)?;
        }
        writeln!(s, "}}\n").map_err(render_err)?;
    }
    Ok(())
}

fn write_context_structs(s: &mut String) -> Result<(), RenderError> {
    writeln!(
        s,
        "public struct CircuitContext {{\n    \
             public var contractAddressBytes: Data\n    \
             public var contractStateBytes: Data\n    \
             public var privateState: Any\n    \
             public var coinPublicKeyBytes: Data\n    \
             public var currentTimeSecs: Int64\n    \
             public var ledgerParametersBytes: Data?\n\
         }}\n"
    )
    .map_err(render_err)?;

    writeln!(
        s,
        "public struct CircuitResults {{\n    \
             public var result: Any\n    \
             public var context: CircuitContext\n    \
             public var inputBytes: Data\n    \
             public var outputBytes: Data\n\
         }}\n\n\
         public struct ConstructorContext {{\n    \
             public var initialPrivateState: Any\n    \
             public var coinPublicKeyBytes: Data\n    \
             public var signingKeyBytes: Data?\n\
         }}\n\n\
         public struct ConstructorResult {{\n    \
             public var initialContractStateBytes: Data\n    \
             public var initialPrivateState: Any\n\
         }}\n"
    )
    .map_err(render_err)
}

fn write_ledger_struct(s: &mut String, model: &BindingModel<'_>) -> Result<(), RenderError> {
    let cap = &model.meta.pascal;
    writeln!(s, "public struct {cap}Ledger {{").map_err(render_err)?;
    for (_, f) in model.exported_ledger() {
        let ty = ledger_field_swift(&f.storage);
        writeln!(s, "    public let {}: {}", f.name, ty).map_err(render_err)?;
    }
    writeln!(s, "}}\n").map_err(render_err)
}

fn write_contract_class(s: &mut String, model: &BindingModel<'_>) -> Result<(), RenderError> {
    let name = &model.meta.name;
    let cap = &model.meta.pascal;
    let cbor_b64 = &model.meta.cbor_base64;
    let provable_list = model
        .meta
        .provable_circuits
        .iter()
        .map(|c| format!("\"{c}\""))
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

    let mut vk_lines = String::new();
    for (k, v) in &model.meta.verifier_key_digests {
        let _ = writeln!(vk_lines, "        \"{k}\": \"{v}\",");
    }

    // Per-contract metadata lives as static lets on the class so
    // `Counter.contractName` / `Registry.contractName` disambiguate.
    writeln!(
        s,
        "public final class {cap} {{\n    \
             public static let contractName: String = \"{name}\"\n    \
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
             public init(witnesses: any Witnesses) throws {{\n        \
                 self.witnessesCallback = witnesses\n        \
                 guard let bytes = Data(base64Encoded: Self.runtimeIrCborBase64) else {{\n            \
                     throw NSError(domain: \"moonproof.contract\", code: 1)\n        \
                 }}\n        \
                 self.runtimeIrCborBytes = bytes\n        \
                 self.executable = try IrExecutable.fromCborSlice(cbor: bytes, witnesses: witnesses)\n        \
                 self.ledgerSchemas = self.executable.ledgerSchemas()\n        \
                 self.circuits = {cap}Circuits(executable: self.executable)\n    \
             }}\n\n    \
             public func initialState(ctx: ConstructorContext{ctor_args_decl}) async throws -> ConstructorResult {{\n        \
                 let record = ConstructorContextRecord(\n            \
                     initialPrivateState: ctx.initialPrivateState as! RuntimeValue,\n            \
                     coinPublicKeyBytes: ctx.coinPublicKeyBytes,\n            \
                     signingKeyBytes: ctx.signingKeyBytes\n        \
                 )\n        \
                 let res = try await executable.initialize(ctx: record, args: {ctor_args_payload})\n        \
                 return ConstructorResult(\n            \
                     initialContractStateBytes: res.initialContractStateBytes,\n            \
                     initialPrivateState: res.initialPrivateState\n        \
                 )\n    \
             }}\n\n    \
             public func ledger(_ state: Data) throws -> {cap}Ledger {{\n        \
                 let handle = try ContractStateHandle.fromBytesWithSchemas(bytes: state, schemas: ledgerSchemas)\n{ledger_body}    \
             }}\n\n    \
             /// Deploy this contract on `chain` and return a typed handle.\n    \
             public static func deploy(\n        \
                 on chain: Chain,\n        \
                 as account: String? = nil,\n        \
                 args: RuntimeValue? = nil,\n        \
                 privateState: RuntimeValue? = nil,\n        \
                 witnesses: Witnesses? = nil\n    \
             ) async throws -> {cap}Handle {{\n        \
                 let contract = try await chain.deploy(\n            \
                     Self.contractName,\n            \
                     as: account,\n            \
                     args: args,\n            \
                     privateState: privateState,\n            \
                     witnesses: witnesses\n        \
                 )\n        \
                 return {cap}Handle(contract: contract)\n    \
             }}\n\n    \
             /// Attach to an already-deployed instance on `chain`.\n    \
             public static func join(\n        \
                 on chain: Chain,\n        \
                 address: String,\n        \
                 privateState: RuntimeValue? = nil,\n        \
                 witnesses: Witnesses? = nil\n    \
             ) async throws -> {cap}Handle {{\n        \
                 let contract = try await chain.join(\n            \
                     Self.contractName,\n            \
                     address: address,\n            \
                     privateState: privateState,\n            \
                     witnesses: witnesses\n        \
                 )\n        \
                 return {cap}Handle(contract: contract)\n    \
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
            .map(|a| format!("{}: {}", a.name, descriptor_swift(&a.arg_type)))
            .collect();
        format!(", {}", parts.join(", "))
    };
    let args_payload = payload_swift(&c.payload, c.arguments, "")?;
    writeln!(
        s,
        "    public func {n}(ctx: CircuitContext{args_decl}) async throws -> CircuitResults {{\n        \
             let record = CircuitCallContextRecord(\n            \
                 contractAddressBytes: ctx.contractAddressBytes,\n            \
                 privateState: ctx.privateState as! RuntimeValue,\n            \
                 coinPublicKeyBytes: ctx.coinPublicKeyBytes,\n            \
                 currentTimeSecs: ctx.currentTimeSecs,\n            \
                 ledgerParametersBytes: ctx.ledgerParametersBytes\n        \
             )\n        \
             let res = try await executable.executeCircuit(circuitName: \"{n}\", ctx: record, contractStateBytes: ctx.contractStateBytes, args: {args_payload})\n        \
             var nextCtx = ctx\n        \
             nextCtx.contractStateBytes = res.nextContractStateBytes\n        \
             nextCtx.privateState = res.nextPrivateState\n        \
             return CircuitResults(\n            \
                 result: res.result,\n            \
                 context: nextCtx,\n            \
                 inputBytes: res.inputBytes,\n            \
                 outputBytes: res.outputBytes\n        \
             )\n    \
         }}",
        n = c.name,
        args_decl = args_decl,
        args_payload = args_payload,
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
        let n = &f.name;
        let line = match &f.storage {
            // The runtime-ffi Counter reader returns a decimal string
            // Counter is u128 on the Rust side; the FFI marshals it
            // as a decimal string. Swift 6 stdlib has UInt128, which
            // matches the source semantics — full range, fixed width.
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

fn write_handle_class(s: &mut String, model: &BindingModel<'_>) -> Result<(), RenderError> {
    let cap = &model.meta.pascal;
    writeln!(
        s,
        "/// Typed handle to a deployed or joined `{cap}` contract on a `Chain`.\n\
         public final class {cap}Handle {{\n    \
             public let contract: Contract\n\n    \
             public init(contract: Contract) {{ self.contract = contract }}\n\n    \
             public var address: String {{ contract.address() }}\n    \
             public var name: String {{ contract.name() }}\n\n    \
             public func asAccount(_ name: String) throws -> {cap}Handle {{\n        \
                 {cap}Handle(contract: try contract.asAccount(name: name))\n    \
             }}\n\n    \
             public func state() async throws -> RuntimeValue {{ try await contract.state() }}\n    \
             public func privateState() async throws -> RuntimeValue {{ try await contract.privateState() }}\n    \
             public func publicState() async throws -> Data {{ try await contract.publicState() }}\n"
    )
    .map_err(render_err)?;

    for c in &model.circuits {
        let args_decl: String = c
            .arguments
            .iter()
            .map(|a| format!("{}: {}", a.name, descriptor_swift(&a.arg_type)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut rv_items = Vec::with_capacity(c.arguments.len());
        for a in c.arguments {
            rv_items.push(arg_conv_swift(a, &a.name)?);
        }
        let rv_arr = format!("[{}]", rv_items.join(", "));
        writeln!(
            s,
            "    public func {n}({args_decl}) async throws -> RuntimeValue {{\n        \
                 try await contract.call(circuit: \"{n}\", args: {rv_arr})\n    \
             }}\n\n    \
             public func {n}Tx({args_decl}) async throws -> Receipt {{\n        \
                 try await contract.tx(circuit: \"{n}\", args: {rv_arr})\n    \
             }}\n",
            n = c.name,
        )
        .map_err(render_err)?;
    }

    for (_, f) in model.exported_ledger() {
        let f_pas = crate::pascal_case(&f.name);
        match &f.storage {
            Storage::Counter => {
                writeln!(
                    s,
                    "    public func read{f_pas}() async throws -> Int64 {{\n        \
                         try await contract.readInt64(\"{n}\")\n    \
                     }}\n",
                    n = f.name,
                )
                .map_err(render_err)?;
            }
            _ => {
                writeln!(
                    s,
                    "    public func read{f_pas}() async throws -> RuntimeValue {{\n        \
                         try await contract.read(field: \"{n}\")\n    \
                     }}\n",
                    n = f.name,
                )
                .map_err(render_err)?;
            }
        }
    }

    writeln!(s, "}}\n").map_err(render_err)
}

fn ledger_field_swift(storage: &Storage) -> String {
    // Map ledger field types to the runtime-ffi typed records exposed
    // through the UniFFI Swift bindgen output.
    match storage {
        Storage::Counter => "UInt64".into(),
        Storage::Cell { .. } => "RuntimeValue".into(),
        Storage::Map { .. } => "[MapEntry]".into(),
        Storage::Set { .. } | Storage::List { .. } => "[RuntimeValue]".into(),
        Storage::MerkleTree { .. } => "MerkleTreeSnapshot".into(),
        Storage::HistoricMerkleTree { .. } => "HistoricMerkleTreeSnapshot".into(),
    }
}

pub(crate) fn descriptor_swift(d: &TypeDescriptor) -> String {
    let leaves = moonproof_codegen_core::host_leaves("swift");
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
        TypeDescriptor::Vector { elt_type, .. } => format!("[{}]", descriptor_swift(elt_type)),
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                "()".into()
            } else {
                format!(
                    "({})",
                    types
                        .iter()
                        .map(descriptor_swift)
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
        TypeDescriptor::Cell { of } => descriptor_swift(of),
        TypeDescriptor::Counter => leaves.counter.clone(),
        TypeDescriptor::Map { key, value } => {
            format!("[{}: {}]", descriptor_swift(key), descriptor_swift(value))
        }
        TypeDescriptor::Set { of } => format!("Set<{}>", descriptor_swift(of)),
        TypeDescriptor::List { of } => format!("[{}]", descriptor_swift(of)),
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
            let _ = writeln!(out, "public struct {name} {{");
            for f in elements {
                let _ = writeln!(
                    out,
                    "    public let {}: {}",
                    f.name,
                    descriptor_swift(&f.field_type)
                );
            }
            // Object keys are the descriptor's field names —
            // `encode_struct` looks each one up by the name the IR
            // declares.
            let _ = writeln!(out, "\n    public func toRuntimeValue() -> RuntimeValue {{");
            let _ = writeln!(out, "        RuntimeValue.object(entries: [");
            for f in elements {
                let member = format!("self.{}", f.name);
                let inner = value_conv(&f.field_type)
                    .ok()
                    .and_then(|c| conv_swift(&c, &member).ok())
                    .unwrap_or_else(|| member.clone());
                let _ = writeln!(
                    out,
                    "            RuntimeValueEntry(key: \"{}\", value: {inner}),",
                    f.name
                );
            }
            let _ = writeln!(out, "        ])\n    }}");
            let _ = writeln!(out, "}}\n");
        }
        TypeDescriptor::Enum { name, elements } => {
            let _ = writeln!(out, "public enum {name}: String {{");
            for v in elements {
                let _ = writeln!(out, "    case {v}");
            }
            // `encode_enum` resolves the variant by name; the enum's
            // raw value already is that name.
            let _ = writeln!(
                out,
                "\n    public func toRuntimeValue() -> RuntimeValue {{\n        \
                 RuntimeValue.str(value: self.rawValue)\n    }}"
            );
            let _ = writeln!(out, "}}\n");
        }
        _ => {}
    }
}
