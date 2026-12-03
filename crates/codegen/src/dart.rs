//! In-process Dart / Flutter emitter — turns a [`TypedContractIR`] into
//! a concise `<name>.dart` source file targeting `package:moonproof_sdk`.
//!
//! Compact standard-library types (`ZswapCoinPublicKey`, `ContractAddress`,
//! `UserAddress`, `Either`, `MerkleTree*`, `LeafPreimage`, curve points) and
//! shared contract deploy/join/handle helpers live once in
//! `package:moonproof_sdk/moonproof_sdk.dart`, so multi-contract projects have
//! zero duplicated boilerplate across generated files.

use std::fmt::Write as _;

use moonproof_codegen_core::{
    to_camel, to_pascal, value_conv, BindingModel, TypedContractIR, ValueConv,
};
use moonproof_runtime_ir::ir::{Argument, Storage, StructField, TypeDescriptor};

use crate::{EmittedContract, RenderError};

const LANG: &str = "dart";

fn conv_dart(conv: &ValueConv, expr: &str) -> String {
    match conv {
        ValueConv::Identity => format!("MoonproofValue.fromDynamic({expr})"),
        ValueConv::Bool => format!("MoonproofBool({expr})"),
        ValueConv::Int => format!("MoonproofInt({expr}.toString())"),
        ValueConv::Field | ValueConv::Bytes => format!("MoonproofBytes({expr})"),
        ValueConv::Str => format!("MoonproofStr({expr})"),
        ValueConv::Struct { .. } | ValueConv::EnumName { .. } => {
            format!("{expr}.toMoonproofValue()")
        }
        ValueConv::Vector(inner) => format!(
            "MoonproofArray({expr}.map((e) => {}).toList(growable: false))",
            conv_dart(inner, "e")
        ),
        ValueConv::Tuple(parts) => {
            let items: Vec<String> = parts
                .iter()
                .enumerate()
                .map(|(i, c)| conv_dart(c, &format!("{expr}.${}", i + 1)))
                .collect();
            format!("MoonproofArray([{}])", items.join(", "))
        }
        ValueConv::JubjubPoint | ValueConv::Curve25519Point => format!(
            "MoonproofObject({{'x': MoonproofBytes({expr}.x), 'y': MoonproofBytes({expr}.y)}})"
        ),
        ValueConv::Secp256k1Point | ValueConv::Secp256r1Point => format!(
            "MoonproofObject({{'x': MoonproofBytes({expr}.x), 'y': MoonproofBytes({expr}.y), \
             'identity': MoonproofBool({expr}.identity)}})"
        ),
        ValueConv::ContractAddress => {
            format!("MoonproofObject({{'bytes': MoonproofBytes({expr})}})")
        }
    }
}

fn arg_conv_dart(a: &Argument, expr: &str) -> Result<String, RenderError> {
    let conv = value_conv(&a.arg_type).map_err(|e| RenderError::new(LANG, e.to_string()))?;
    Ok(conv_dart(&conv, expr))
}

fn escape_dart_keyword(ident: &str) -> String {
    const DART_KEYWORDS: &[&str] = &[
        "assert", "break", "case", "catch", "class", "const", "continue", "default", "do", "else",
        "enum", "extends", "false", "final", "finally", "for", "if", "in", "is", "new", "null",
        "rethrow", "return", "super", "switch", "this", "throw", "true", "try", "var", "void",
        "while", "with",
    ];
    if DART_KEYWORDS.contains(&ident) {
        format!("{ident}_")
    } else {
        ident.to_owned()
    }
}

pub(crate) fn camel(s: &str) -> String {
    let base = to_camel(s);
    if base == "_" {
        return base;
    }
    escape_dart_keyword(&base)
}

pub(crate) fn dart_param(s: &str) -> String {
    let id = camel(s);
    if id == "contract" {
        "contract_".to_owned()
    } else {
        id
    }
}

pub(crate) fn dart_type(s: &str) -> String {
    let base = to_pascal(s);
    if base == "_" {
        return base;
    }
    escape_dart_keyword(&base)
}

pub(crate) fn dart_enum_variant(s: &str) -> String {
    const ENUM_FORBIDDEN: &[&str] = &[
        "values",
        "index",
        "name",
        "hashCode",
        "runtimeType",
        "toString",
        "toMoonproofValue",
    ];
    let id = camel(s);
    if ENUM_FORBIDDEN.contains(&id.as_str()) {
        format!("{id}_")
    } else {
        id
    }
}

fn dart_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('\'');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

fn dart_stem(s: &str) -> String {
    to_camel(s)
}

/// Returns `true` when `d` matches a canonical Compact stdlib struct already
/// exported by `package:moonproof_sdk/moonproof_sdk.dart`.
fn is_sdk_builtin_struct(d: &TypeDescriptor) -> bool {
    let TypeDescriptor::Struct { name, elements } = d else {
        return false;
    };
    let is_bytes32_field = |f: &StructField, expected: &str| {
        f.name == expected && matches!(f.field_type, TypeDescriptor::Bytes { length: 32 })
    };
    match name.as_str() {
        "ZswapCoinPublicKey" | "ContractAddress" | "UserAddress" => {
            elements.len() == 1 && is_bytes32_field(&elements[0], "bytes")
        }
        "Either" => crate::is_oz_either_struct(name, elements),
        "MerkleTreeDigest" => {
            elements.len() == 1
                && elements[0].name == "field"
                && matches!(elements[0].field_type, TypeDescriptor::Field)
        }
        "MerkleTreePathEntry" => {
            elements.len() == 2
                && elements[0].name == "sibling"
                && elements[1].name == "goes_left"
                && matches!(elements[1].field_type, TypeDescriptor::Boolean)
        }
        "MerkleTreePath" => {
            elements.len() == 2
                && is_bytes32_field(&elements[0], "leaf")
                && elements[1].name == "path"
                && matches!(elements[1].field_type, TypeDescriptor::Vector { .. })
        }
        "LeafPreimage" => {
            elements.len() == 2
                && elements[0].name == "domain_sep"
                && matches!(elements[0].field_type, TypeDescriptor::Bytes { .. })
                && elements[1].name == "data"
                && matches!(elements[1].field_type, TypeDescriptor::Bytes { .. })
        }
        _ => false,
    }
}

pub fn emit(typed: &TypedContractIR) -> crate::Result<EmittedContract> {
    let model = BindingModel::build(typed).map_err(|e| RenderError::new(LANG, e.to_string()))?;
    let name = &model.meta.name;
    let cap = dart_type(&model.meta.pascal);

    let mut s = String::new();
    write_preamble(&mut s, &model)?;

    let mut decls = String::new();
    for desc in model.public_nominals() {
        if !is_sdk_builtin_struct(desc) {
            render_nominal(desc, &mut decls);
        }
    }
    if !decls.is_empty() {
        s.push_str(&decls);
    }

    write_args_class(&mut s, &model, &cap)?;
    write_contract_class(&mut s, &model, name, &cap)?;
    write_handle_class(&mut s, &model, &cap)?;

    Ok(EmittedContract {
        source: s,
        source_filename: format!("{name}.dart"),
        runtime_ir_cbor: Vec::new(),
        runtime_ir_filename: format!("{name}.runtime-ir.cbor"),
    })
}

fn write_preamble(s: &mut String, model: &BindingModel<'_>) -> Result<(), RenderError> {
    writeln!(
        s,
        "// AUTO-GENERATED by moonproof-codegen v{ver} from compactc {cv}\n\
         // language: {lv}, runtime: {rv}, schema: v{sv}\n\
         // Do not edit by hand. Re-run `moonproof codegen --lang dart`.\n\n\
         import 'dart:typed_data';\n\n\
         import 'package:moonproof_sdk/moonproof_sdk.dart';\n",
        ver = env!("CARGO_PKG_VERSION"),
        cv = model.meta.compiler_version,
        lv = model.meta.language_version,
        rv = model.meta.runtime_version,
        sv = model.meta.schema_version,
    )
    .map_err(render_err)
}

fn write_args_class(
    s: &mut String,
    model: &BindingModel<'_>,
    cap: &str,
) -> Result<(), RenderError> {
    if model.constructor.arguments.is_empty() {
        writeln!(
            s,
            "class {cap}Args implements MoonproofEncodable {{\n  const {cap}Args();\n\n  \
             @override\n  MoonproofValue toMoonproofValue() => const MoonproofNull();\n}}\n"
        )
        .map_err(render_err)?;
    } else {
        writeln!(
            s,
            "class {cap}Args implements MoonproofEncodable {{\n  const {cap}Args({{"
        )
        .map_err(render_err)?;
        for a in model.constructor.arguments {
            writeln!(s, "    required this.{},", camel(&a.name)).map_err(render_err)?;
        }
        writeln!(s, "  }});").map_err(render_err)?;
        for a in model.constructor.arguments {
            writeln!(
                s,
                "  final {} {};",
                descriptor_dart(&a.arg_type),
                camel(&a.name)
            )
            .map_err(render_err)?;
        }
        let body = if model.constructor.arguments.len() == 1 {
            let a = &model.constructor.arguments[0];
            arg_conv_dart(a, &camel(&a.name))?
        } else {
            let mut items = Vec::with_capacity(model.constructor.arguments.len());
            for a in model.constructor.arguments {
                items.push(arg_conv_dart(a, &camel(&a.name))?);
            }
            format!("MoonproofArray([{}])", items.join(", "))
        };
        writeln!(
            s,
            "\n  @override\n  MoonproofValue toMoonproofValue() => {body};\n}}\n"
        )
        .map_err(render_err)?;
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
    let name_lit = dart_str(name);
    let provable_list = model
        .meta
        .provable_circuits
        .iter()
        .map(|c| dart_str(c))
        .collect::<Vec<_>>()
        .join(", ");
    let mut vk_lines = String::new();
    for (k, v) in &model.meta.verifier_key_digests {
        let _ = writeln!(vk_lines, "    {}: {},", dart_str(k), dart_str(v));
    }

    writeln!(
        s,
        "abstract final class {cap} {{\n  \
             static const String contractName = {name_lit};\n  \
             static const List<String> provableCircuits = [{provable_list}];\n  \
             static const Map<String, String> verifierKeyDigests = {{\n{vk_lines}  \
             }};\n  \
             static const String runtimeIrCborBase64 = '{cbor_b64}';\n\n  \
             static Future<{cap}Handle> deploy(\n    \
                 MoonproofChain chain, {{\n    \
                 String? account,\n    \
                 Object? args,\n    \
                 Object? privateState,\n    \
                 Object? witnesses,\n  \
             }}) =>\n      \
                 MoonproofContractBinding.deploy(\n        \
                     chain: chain,\n        \
                     contractName: contractName,\n        \
                     runtimeIrCborBase64: runtimeIrCborBase64,\n        \
                     wrap: {cap}Handle.new,\n        \
                     account: account,\n        \
                     args: args,\n        \
                     privateState: privateState,\n        \
                     witnesses: witnesses,\n      \
                 );\n\n  \
             static Future<{cap}Handle> join(\n    \
                 MoonproofChain chain,\n    \
                 String address, {{\n    \
                 Object? privateState,\n    \
                 Object? witnesses,\n  \
             }}) =>\n      \
                 MoonproofContractBinding.join(\n        \
                     chain: chain,\n        \
                     contractName: contractName,\n        \
                     runtimeIrCborBase64: runtimeIrCborBase64,\n        \
                     address: address,\n        \
                     wrap: {cap}Handle.new,\n        \
                     privateState: privateState,\n        \
                     witnesses: witnesses,\n      \
                 );\n\
         }}\n"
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
        "class {cap}Handle extends MoonproofContractHandle {{\n  \
             const {cap}Handle(super.contract);\n\n  \
             {cap}Handle asAccount(String name) => {cap}Handle(contract.asAccount(name));\n"
    )
    .map_err(render_err)?;

    for c in &model.circuits {
        let method = camel(c.name);
        let args_decl: String = c
            .arguments
            .iter()
            .map(|a| format!("{} {}", descriptor_dart(&a.arg_type), dart_param(&a.name)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut rv_items = Vec::with_capacity(c.arguments.len());
        for a in c.arguments {
            rv_items.push(arg_conv_dart(a, &dart_param(&a.name))?);
        }
        let rv_list = if rv_items.is_empty() {
            "const []".to_owned()
        } else {
            format!("[{}]", rv_items.join(", "))
        };
        let n_pas = to_pascal(c.name);
        let wire_lit = dart_str(c.name);
        writeln!(
            s,
            "  Future<MoonproofValue> {method}({args_decl}) =>\n      \
                 contract.call({wire_lit}, {rv_list});\n  \
             Future<Uint8List> prove{n_pas}({args_decl}) =>\n      \
                 contract.prove({wire_lit}, {rv_list});\n",
        )
        .map_err(render_err)?;
    }

    for (_, f) in model.exported_ledger() {
        let f_pas = to_pascal(&f.name);
        let f_cam = dart_stem(&f.name);
        let wire_lit = dart_str(&f.name);
        match &f.storage {
            Storage::Counter => {
                writeln!(
                    s,
                    "  Future<BigInt> read{f_pas}() => readCounter({wire_lit});",
                )
                .map_err(render_err)?;
            }
            Storage::MerkleTree { .. } | Storage::HistoricMerkleTree { .. } => {
                writeln!(
                    s,
                    "  Future<MoonproofValue> read{f_pas}() => contract.read({wire_lit});\n  \
                     Future<MoonproofValue?> {f_cam}MerklePath(Uint8List leaf, {{int? index}}) =>\n      \
                         contract.merklePath({wire_lit}, MoonproofBytes(leaf), index: index);",
                )
                .map_err(render_err)?;
            }
            _ => {
                writeln!(
                    s,
                    "  Future<MoonproofValue> read{f_pas}() => contract.read({wire_lit});",
                )
                .map_err(render_err)?;
            }
        }
    }

    writeln!(s, "}}").map_err(render_err)
}

fn render_err(e: std::fmt::Error) -> RenderError {
    RenderError::new(LANG, e.to_string())
}

pub(crate) fn descriptor_dart(d: &TypeDescriptor) -> String {
    let leaves = moonproof_codegen_core::host_leaves("dart");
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
        TypeDescriptor::Vector { elt_type, .. } => format!("List<{}>", descriptor_dart(elt_type)),
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                "()".into()
            } else {
                format!(
                    "({})",
                    types
                        .iter()
                        .map(descriptor_dart)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        }
        TypeDescriptor::Struct { name, .. }
        | TypeDescriptor::Enum { name, .. }
        | TypeDescriptor::Alias { name, .. } => dart_type(name),
        TypeDescriptor::Contract { .. } => leaves.contract.clone(),
        TypeDescriptor::Unknown => leaves.unknown.clone(),
        TypeDescriptor::Cell { of } => descriptor_dart(of),
        TypeDescriptor::Counter => leaves.counter.clone(),
        TypeDescriptor::Map { key, value } => {
            format!("Map<{}, {}>", descriptor_dart(key), descriptor_dart(value))
        }
        TypeDescriptor::Set { of } => format!("Set<{}>", descriptor_dart(of)),
        TypeDescriptor::List { of } => format!("List<{}>", descriptor_dart(of)),
        TypeDescriptor::MerkleTree { .. } | TypeDescriptor::HistoricMerkleTree { .. } => {
            "Object?".into()
        }
    }
}

fn render_nominal(d: &TypeDescriptor, out: &mut String) {
    match d {
        TypeDescriptor::Struct { name, elements } => {
            let ty = dart_type(name);
            let _ = writeln!(out, "class {ty} implements MoonproofEncodable {{");
            if elements.is_empty() {
                let _ = writeln!(out, "  const {ty}();");
                let _ = writeln!(
                    out,
                    "\n  @override\n  MoonproofValue toMoonproofValue() => const MoonproofObject({{}});\n}}\n"
                );
                return;
            }
            let _ = writeln!(out, "  const {ty}({{");
            for f in elements {
                let _ = writeln!(out, "    required this.{},", camel(&f.name));
            }
            let _ = writeln!(out, "  }});");
            for f in elements {
                let _ = writeln!(
                    out,
                    "  final {} {};",
                    descriptor_dart(&f.field_type),
                    camel(&f.name)
                );
            }
            let _ = writeln!(
                out,
                "\n  @override\n  MoonproofValue toMoonproofValue() => MoonproofObject({{"
            );
            for f in elements {
                let member = camel(&f.name);
                let inner = value_conv(&f.field_type).map_or_else(
                    |_| format!("MoonproofValue.fromDynamic({member})"),
                    |c| conv_dart(&c, &member),
                );
                let _ = writeln!(out, "        {}: {inner},", dart_str(&f.name));
            }
            let _ = writeln!(out, "      }});\n}}\n");
        }
        TypeDescriptor::Enum { name, elements } => {
            let ty = dart_type(name);
            let needs_wire = elements.iter().any(|v| dart_enum_variant(v) != *v);
            let _ = writeln!(out, "enum {ty} implements MoonproofEncodable {{");
            if needs_wire {
                for (idx, v) in elements.iter().enumerate() {
                    let sep = if idx + 1 == elements.len() { ";" } else { "," };
                    let _ = writeln!(out, "  {}({}){sep}", dart_enum_variant(v), dart_str(v));
                }
                let _ = writeln!(
                    out,
                    "\n  const {ty}(this.wireName);\n  final String wireName;\n\n  \
                     @override\n  MoonproofValue toMoonproofValue() => MoonproofStr(wireName);\n}}\n"
                );
            } else {
                for (idx, v) in elements.iter().enumerate() {
                    let sep = if idx + 1 == elements.len() { ";" } else { "," };
                    let _ = writeln!(out, "  {v}{sep}");
                }
                let _ = writeln!(
                    out,
                    "\n  @override\n  MoonproofValue toMoonproofValue() => MoonproofStr(name);\n}}\n"
                );
            }
        }
        _ => {}
    }
}
