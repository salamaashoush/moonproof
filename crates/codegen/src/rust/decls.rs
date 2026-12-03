//! Sibling-type declarations — every nominal `Struct` / `Enum`
//! descriptor referenced by the contract surfaces here as a
//! standalone Rust item plus the `From<types::Foo> for RuntimeValue`
//! / `TryFrom<RuntimeValue> for types::Foo` impls that drive the
//! single-walker projection pipeline.
//!
//! Lives inside `pub mod types { ... }` in the generated module to
//! sidestep collisions with crate-root types like
//! `moonproof_runtime::ContractAddress`.

use std::collections::BTreeSet;

use proc_macro2::{Literal, TokenStream};
use quote::quote;

use moonproof_codegen_core::{
    BindingKind, BindingModel, NominalDecl, RustBinding, TypedContractIR,
};
use moonproof_runtime_ir::ir::TypeDescriptor;

use crate::rust::error::Result;
use crate::rust::naming::{field_ident, ident, ty_from_str, type_ident, variant_ident};
use crate::rust::surface::{encode_expr_with, needs_custom_codec, project_expr_with};

/// Return the canonical `moonproof_runtime::compact_types` item name if `decl`
/// matches a standard Compact stdlib struct layout exactly. Re-exporting these
/// instead of re-declaring them avoids duplicating struct definitions and
/// `From`/`TryFrom<RuntimeValue>` impls across every generated contract, AND
/// makes types like `ZswapCoinPublicKey` and `Either` identical across contracts.
fn canonical_runtime_struct(decl: &NominalDecl) -> Option<&'static str> {
    let field_sig = |idx: usize, name: &str, rendered: &str| -> bool {
        decl.fields
            .get(idx)
            .is_some_and(|f| f.name == name && f.binding.rendered == rendered)
    };
    match (decl.ir_name.as_str(), decl.fields.len()) {
        ("ZswapCoinPublicKey", 1) if field_sig(0, "bytes", "[u8; 32]") => {
            Some("ZswapCoinPublicKey")
        }
        ("ContractAddress", 1) if field_sig(0, "bytes", "[u8; 32]") => Some("ContractAddress"),
        ("UserAddress", 1) if field_sig(0, "bytes", "[u8; 32]") => Some("UserAddress"),
        ("MerkleTreeDigest", 1) if field_sig(0, "field", "[u8; 32]") => Some("MerkleTreeDigest"),
        ("MerkleTreePathEntry", 2)
            if decl.fields[0].name == "sibling"
                && matches!(
                    &decl.fields[0].binding.kind,
                    BindingKind::Struct(d)
                        if d.ir_name == "MerkleTreeDigest"
                            && d.fields.len() == 1
                            && d.fields[0].name == "field"
                            && d.fields[0].binding.rendered == "[u8; 32]"
                )
                && field_sig(1, "goes_left", "bool") =>
        {
            Some("MerkleTreePathEntry")
        }
        ("ShieldedCoinInfo", 3)
            if field_sig(0, "nonce", "[u8; 32]")
                && field_sig(1, "color", "[u8; 32]")
                && field_sig(2, "value", "u128") =>
        {
            Some("ShieldedCoinInfo")
        }
        ("QualifiedShieldedCoinInfo", 4)
            if field_sig(0, "nonce", "[u8; 32]")
                && field_sig(1, "color", "[u8; 32]")
                && field_sig(2, "value", "u128")
                && field_sig(3, "mt_index", "u64") =>
        {
            Some("QualifiedShieldedCoinInfo")
        }
        ("Either", 3) if is_oz_owner_either(decl) => Some("OwnerEither"),
        _ => None,
    }
}

fn is_oz_owner_either(decl: &NominalDecl) -> bool {
    if decl.ir_name != "Either" || decl.fields.len() != 3 {
        return false;
    }
    let f0 = &decl.fields[0];
    let f1 = &decl.fields[1];
    let f2 = &decl.fields[2];
    if f0.name != "is_left"
        || f0.binding.rendered != "bool"
        || f1.name != "left"
        || f2.name != "right"
    {
        return false;
    }
    let left_is_zswap = matches!(
        &f1.binding.kind,
        BindingKind::Struct(d)
            if d.ir_name == "ZswapCoinPublicKey"
                && d.fields.len() == 1
                && d.fields[0].name == "bytes"
                && d.fields[0].binding.rendered == "[u8; 32]"
    );
    let right_is_contract = matches!(
        &f2.binding.kind,
        BindingKind::Struct(d)
            if d.ir_name == "ContractAddress"
                && d.fields.len() == 1
                && d.fields[0].name == "bytes"
                && d.fields[0].binding.rendered == "[u8; 32]"
    );
    left_is_zswap && right_is_contract
}

/// Walk the contract's descriptor table and emit one struct / enum
/// declaration + value-projection impls per unique canonical name.
/// Iteration order matches the IR's declaration order so output is
/// deterministic.
pub fn emit_types_module(typed: &TypedContractIR) -> Result<TokenStream> {
    // Only emit nominal types actually reachable from the contract's public
    // surface (constructor, exported provable circuits, witnesses, and
    // exported ledger fields) — matched by full structural TypeDescriptor so
    // an unused disambiguated specialization (e.g. `Maybe_d18`) is not emitted
    // just because another `Maybe` specialization is reachable.
    let reachable_descs: Vec<TypeDescriptor> = BindingModel::build(typed)
        .map_or_default(|model| model.nominals.into_iter().cloned().collect());
    let is_reachable = |desc: Option<&TypeDescriptor>| -> bool {
        desc.is_some_and(|d| reachable_descs.iter().any(|r| r == d))
    };

    let mut emitted_decls: BTreeSet<String> = BTreeSet::new();
    let mut emitted_impls: BTreeSet<String> = BTreeSet::new();
    let mut decl_items: Vec<TokenStream> = Vec::new();
    let mut impl_items: Vec<TokenStream> = Vec::new();
    let mut needs_serde_use = false;

    for (descriptor_id, binding) in &typed.descriptor_bindings {
        let descriptor = typed.runtime_ir.descriptors.get(descriptor_id);
        match &binding.kind {
            BindingKind::Struct(decl) => {
                if !is_reachable(descriptor) {
                    continue;
                }
                if let Some(rt_name) = canonical_runtime_struct(decl) {
                    if emitted_decls.insert(decl.canonical_name.clone()) {
                        let rt_id = ident(rt_name);
                        let local_id = type_ident(&decl.canonical_name);
                        if rt_name == decl.canonical_name {
                            decl_items.push(quote! {
                                pub use ::moonproof::__codegen::runtime::compact_types::#rt_id;
                            });
                        } else {
                            decl_items.push(quote! {
                                pub use ::moonproof::__codegen::runtime::compact_types::#rt_id as #local_id;
                            });
                        }
                    }
                    // Canonical runtime types already implement From/TryFrom<RuntimeValue>.
                    emitted_impls.insert(decl.canonical_name.clone());
                    continue;
                }
                if emitted_decls.insert(decl.canonical_name.clone()) {
                    needs_serde_use = true;
                    decl_items.push(emit_struct_decl(decl)?);
                }
                if emitted_impls.insert(decl.canonical_name.clone()) {
                    let elements = match descriptor {
                        Some(TypeDescriptor::Struct { elements, .. }) => Some(elements.as_slice()),
                        _ => None,
                    };
                    impl_items.push(emit_struct_conversions(decl, elements, typed)?);
                }
            }
            BindingKind::Enum(decl) => {
                if !is_reachable(descriptor) {
                    continue;
                }
                if emitted_decls.insert(decl.canonical_name.clone()) {
                    needs_serde_use = true;
                    decl_items.push(emit_enum_decl(decl));
                }
                if emitted_impls.insert(decl.canonical_name.clone()) {
                    impl_items.push(emit_enum_conversions(decl));
                }
            }
            _ => {}
        }
    }
    let serde_use = if needs_serde_use {
        quote! { use ::moonproof::__codegen::serde::{Serialize, Deserialize}; }
    } else {
        TokenStream::new()
    };
    Ok(quote! {
        #[doc = "Compact struct/enum types declared by the contract."]
        pub mod types {
            #serde_use
            #( #decl_items )*
        }
        #( #impl_items )*
    })
}

fn emit_struct_decl(decl: &NominalDecl) -> Result<TokenStream> {
    let name = type_ident(&decl.canonical_name);
    let ir_name_doc = format!(
        "Compact struct `{}` (canonical: `{}`).",
        decl.ir_name, decl.canonical_name
    );

    if decl.fields.is_empty() {
        return Ok(quote! {
            #[doc = #ir_name_doc]
            #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
            #[serde(crate = "::moonproof::__codegen::serde")]
            pub struct #name;
        });
    }

    let mut fields = Vec::with_capacity(decl.fields.len());
    for f in &decl.fields {
        let n = field_ident(&f.name);
        let t = ty_from_str(field_type_path(&f.binding).as_str())?;
        fields.push(quote! { pub #n: #t });
    }

    Ok(quote! {
        #[doc = #ir_name_doc]
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(crate = "::moonproof::__codegen::serde")]
        pub struct #name {
            #( #fields ),*
        }
    })
}

fn emit_struct_conversions(
    decl: &NominalDecl,
    descriptor_elements: Option<&[moonproof_runtime_ir::ir::StructField]>,
    typed: &TypedContractIR,
) -> Result<TokenStream> {
    let name = type_ident(&decl.canonical_name);
    let type_label = Literal::string(&format!("types::{name}"));

    if decl.fields.is_empty() {
        return Ok(quote! {
            impl ::std::convert::From<types::#name> for RuntimeValue {
                fn from(_: types::#name) -> Self {
                    RuntimeValue::Object(::std::collections::BTreeMap::new())
                }
            }
            impl ::std::convert::TryFrom<RuntimeValue> for types::#name {
                type Error = ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError;
                fn try_from(_: RuntimeValue) -> ::std::result::Result<Self, Self::Error> {
                    Ok(types::#name)
                }
            }
        });
    }

    let mut field_encodes: Vec<TokenStream> = Vec::with_capacity(decl.fields.len());
    let mut field_projections: Vec<TokenStream> = Vec::with_capacity(decl.fields.len());

    for (idx, f) in decl.fields.iter().enumerate() {
        let wire_name = descriptor_elements
            .and_then(|elems| elems.get(idx))
            .map_or_else(
                || f.name.strip_prefix("r#").unwrap_or(&f.name),
                |e| e.name.as_str(),
            );
        let n_id = field_ident(wire_name);
        let n_lit = Literal::string(wire_name);
        let field_desc = descriptor_elements
            .and_then(|elems| elems.get(idx))
            .map(|e| &e.field_type);
        let src_field = quote! { src.#n_id };
        let enc_expr = if let Some(desc) = field_desc {
            encode_expr_with(desc, &src_field)?
        } else {
            quote! { RuntimeValue::from(#src_field) }
        };
        field_encodes.push(quote! { (#n_lit.to_owned(), #enc_expr) });

        let proj_field = match field_desc {
            Some(desc) if needs_custom_codec(desc) => {
                let raw_val =
                    quote! { compact_rt::take_raw_field(&mut __obj, #n_lit, #type_label)? };
                let inner = project_expr_with(desc, &raw_val, Some(typed))?;
                quote! { #n_id: #inner }
            }
            _ => quote! {
                #n_id: compact_rt::take_field(&mut __obj, #n_lit, #type_label)?
            },
        };
        field_projections.push(proj_field);
    }

    Ok(quote! {
        impl ::std::convert::From<types::#name> for RuntimeValue {
            fn from(src: types::#name) -> Self {
                RuntimeValue::Object(::std::collections::BTreeMap::from([
                    #( #field_encodes ),*
                ]))
            }
        }

        impl ::std::convert::TryFrom<RuntimeValue> for types::#name {
            type Error = ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError;
            fn try_from(value: RuntimeValue) -> ::std::result::Result<Self, Self::Error> {
                let mut __obj = compact_rt::expect_object(value, #type_label)?;
                Ok(types::#name { #( #field_projections ),* })
            }
        }
    })
}

fn emit_enum_decl(decl: &NominalDecl) -> TokenStream {
    let name = type_ident(&decl.canonical_name);
    let ir_name_doc = format!(
        "Compact enum `{}` (canonical: `{}`).",
        decl.ir_name, decl.canonical_name
    );
    let variants: Vec<TokenStream> = decl
        .enum_variants
        .iter()
        .map(|v| {
            let id = variant_ident(v);
            quote! { #id }
        })
        .collect();
    quote! {
        #[doc = #ir_name_doc]
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(crate = "::moonproof::__codegen::serde")]
        pub enum #name {
            #( #variants ),*
        }
    }
}

fn emit_enum_conversions(decl: &NominalDecl) -> TokenStream {
    let name = type_ident(&decl.canonical_name);
    let type_label = Literal::string(&format!("types::{name}"));
    let enc_arms: Vec<TokenStream> = decl
        .enum_variants
        .iter()
        .map(|v| {
            let id = variant_ident(v);
            let lit = Literal::string(v);
            quote! { types::#name::#id => RuntimeValue::String(#lit.to_owned()) }
        })
        .collect();
    let proj_arms: Vec<TokenStream> = decl
        .enum_variants
        .iter()
        .map(|v| {
            let id = variant_ident(v);
            let lit = Literal::string(v);
            quote! { #lit => Ok(types::#name::#id) }
        })
        .collect();

    quote! {
        impl ::std::convert::From<types::#name> for RuntimeValue {
            fn from(src: types::#name) -> Self {
                match src {
                    #( #enc_arms ),*
                }
            }
        }

        impl ::std::convert::TryFrom<RuntimeValue> for types::#name {
            type Error = ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError;
            fn try_from(value: RuntimeValue) -> ::std::result::Result<Self, Self::Error> {
                match compact_rt::expect_string(value, #type_label)?.as_str() {
                    #( #proj_arms ),* ,
                    other => Err(compact_rt::unknown_variant(other, #type_label)),
                }
            }
        }
    }
}

/// Inside the `types` submodule, nominal references stay bare
/// (`Either`).  Outside, callers must qualify (`types::Either`) — the
/// circuit-method emitter handles that explicitly.  This helper
/// returns the name as it appears *inside* the module, matching the
/// `decls.rs` emission scope.
fn field_type_path(binding: &RustBinding) -> String {
    binding.rendered.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_codegen_core::{NominalField, RustBinding};

    fn primitive(rendered: &str) -> RustBinding {
        RustBinding {
            rendered: rendered.into(),
            kind: BindingKind::Primitive,
        }
    }

    fn fixture() -> TypedContractIR {
        let mut p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.push("test-fixtures/contracts/counter");
        moonproof_codegen_core::load_typed_contract_ir("counter", &p).unwrap()
    }

    #[test]
    fn emit_struct_renders_decl() {
        let decl = NominalDecl {
            ir_name: "Either".into(),
            canonical_name: "Either".into(),
            fields: vec![
                NominalField {
                    name: "is_left".into(),
                    binding: primitive("bool"),
                },
                NominalField {
                    name: "left".into(),
                    binding: RustBinding {
                        rendered: "[u8; 32]".into(),
                        kind: BindingKind::Array,
                    },
                },
            ],
            enum_variants: vec![],
        };
        // Pass `None` for descriptor_elements — falls back to the
        // generic trait-call path. Test only exercises field decl
        // shape (the From/TryFrom impls compile-check separately via
        // the emit-and-compile integration test).
        let s = emit_struct_decl(&decl).unwrap();
        let pretty = prettyplease::unparse(&syn::parse2(quote! { mod m { #s } }).unwrap());
        assert!(pretty.contains("pub struct Either"));
        assert!(pretty.contains("pub is_left: bool"));
        assert!(pretty.contains("pub left: [u8; 32]"));

        let conv = emit_struct_conversions(&decl, None, &fixture()).unwrap();
        let conv_pretty = prettyplease::unparse(&syn::parse2(quote! { mod m { #conv } }).unwrap());
        assert!(conv_pretty.contains("impl ::std::convert::From<types::Either>"));
        assert!(conv_pretty.contains("impl ::std::convert::TryFrom<"));
    }

    #[test]
    fn emit_struct_with_vector_of_nominal_qualifies_and_loops() {
        use moonproof_runtime_ir::ir::StructField;
        let entry_desc = TypeDescriptor::Struct {
            name: "MerkleTreePathEntry".into(),
            elements: vec![StructField {
                name: "goes_left".into(),
                field_type: TypeDescriptor::Boolean,
            }],
        };
        let path_elements = vec![
            StructField {
                name: "leaf".into(),
                field_type: TypeDescriptor::Bytes { length: 32 },
            },
            StructField {
                name: "path".into(),
                field_type: TypeDescriptor::Vector {
                    length: 8,
                    elt_type: Box::new(entry_desc),
                },
            },
        ];
        let decl = NominalDecl {
            ir_name: "MerkleTreePath".into(),
            canonical_name: "MerkleTreePath".into(),
            fields: vec![
                NominalField {
                    name: "leaf".into(),
                    binding: RustBinding {
                        rendered: "[u8; 32]".into(),
                        kind: BindingKind::Array,
                    },
                },
                NominalField {
                    name: "path".into(),
                    binding: RustBinding {
                        rendered: "[MerkleTreePathEntry; 8]".into(),
                        kind: BindingKind::Array,
                    },
                },
            ],
            enum_variants: vec![],
        };
        let conv = emit_struct_conversions(&decl, Some(&path_elements), &fixture()).unwrap();
        let pretty = prettyplease::unparse(&syn::parse2(quote! { mod m { #conv } }).unwrap());
        assert!(
            pretty.contains("types::MerkleTreePathEntry") && pretty.contains("decode_array"),
            "expected qualified array element projection in:\n{pretty}"
        );
        assert!(
            pretty.contains("encode_array"),
            "expected vector array encoding in:\n{pretty}"
        );
    }
}
