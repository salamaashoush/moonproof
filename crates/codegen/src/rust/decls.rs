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
use crate::rust::naming::{ident, ty_from_str};
use crate::rust::surface::{
    contains_vector, encode_call_with, project_call_with, render_rust_type_with,
};

/// Walk the contract's descriptor table and emit one struct / enum
/// declaration + value-projection impls per unique canonical name.
/// Iteration order matches the IR's declaration order so output is
/// deterministic.
pub fn emit_types_module(typed: &TypedContractIR) -> Result<TokenStream> {
    // Only emit nominal types actually reachable from the contract's public
    // surface (constructor, exported provable circuits, witnesses, and
    // exported ledger fields) — omitting unused Compact stdlib descriptors.
    let reachable_names: BTreeSet<String> = BindingModel::build(typed).map_or_default(|model| {
        model
            .nominals
            .into_iter()
            .filter_map(|d| match d {
                TypeDescriptor::Struct { name, .. } | TypeDescriptor::Enum { name, .. } => {
                    Some(name.clone())
                }
                _ => None,
            })
            .collect()
    });

    let mut emitted_decls: BTreeSet<String> = BTreeSet::new();
    let mut emitted_impls: BTreeSet<String> = BTreeSet::new();
    let mut decl_items: Vec<TokenStream> = Vec::new();
    let mut impl_items: Vec<TokenStream> = Vec::new();

    for (descriptor_id, binding) in &typed.descriptor_bindings {
        let descriptor = typed.runtime_ir.descriptors.get(descriptor_id);
        match &binding.kind {
            BindingKind::Struct(decl) => {
                if !reachable_names.contains(&decl.ir_name) {
                    continue;
                }
                if emitted_decls.insert(decl.canonical_name.clone()) {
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
                if !reachable_names.contains(&decl.ir_name) {
                    continue;
                }
                if emitted_decls.insert(decl.canonical_name.clone()) {
                    decl_items.push(emit_enum_decl(decl));
                }
                if emitted_impls.insert(decl.canonical_name.clone()) {
                    impl_items.push(emit_enum_conversions(decl));
                }
            }
            _ => {}
        }
    }
    Ok(quote! {
        #[doc = "Compact struct/enum types declared by the contract."]
        #[doc = "Lives in a submodule to avoid colliding with runtime types."]
        pub mod types {
            use ::moonproof::__codegen::serde::{Serialize, Deserialize};
            #( #decl_items )*
        }
        // Conversion impls live OUTSIDE the `types` module so they can
        // reference `types::Foo` (the path codegen emits via
        // `walk_descriptor`) consistently across nested nominals and
        // primitive bridging.
        #( #impl_items )*
    })
}

fn emit_struct_decl(decl: &NominalDecl) -> Result<TokenStream> {
    let name = ident(&decl.canonical_name);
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
        let n = ident(&f.name);
        let t = ty_from_str(field_type_path(&f.binding).as_str())?;
        fields.push(quote! { pub #n: #t });
    }

    let oz_either_factories = emit_oz_either_factories(decl, &name);

    Ok(quote! {
        #[doc = #ir_name_doc]
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(crate = "::moonproof::__codegen::serde")]
        pub struct #name {
            #( #fields ),*
        }
        #oz_either_factories
    })
}

/// Emit `coin_public_key([u8; 32])` and `contract([u8; 32])` factory helpers
/// when a Compact struct matches the `OpenZeppelin` `Either<ZswapCoinPublicKey,
/// ContractAddress>` owner shape.
fn emit_oz_either_factories(decl: &NominalDecl, name: &proc_macro2::Ident) -> TokenStream {
    if decl.ir_name != "Either" || decl.fields.len() != 3 {
        return TokenStream::new();
    }
    let f0 = &decl.fields[0];
    let f1 = &decl.fields[1];
    let f2 = &decl.fields[2];
    if f0.name != "is_left"
        || f0.binding.rendered != "bool"
        || f1.name != "left"
        || f2.name != "right"
    {
        return TokenStream::new();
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
    if !left_is_zswap || !right_is_contract {
        return TokenStream::new();
    }
    let left_ty = ident(&f1.binding.rendered);
    let right_ty = ident(&f2.binding.rendered);
    quote! {
        impl #name {
            #[doc = "Construct the `Left(ZswapCoinPublicKey)` variant (e.g. a wallet or account owner)."]
            #[must_use]
            pub const fn coin_public_key(bytes: [u8; 32]) -> Self {
                Self {
                    is_left: true,
                    left: #left_ty { bytes },
                    right: #right_ty { bytes: [0u8; 32] },
                }
            }

            #[doc = "Construct the `Right(ContractAddress)` variant (e.g. a contract owner)."]
            #[must_use]
            pub const fn contract(bytes: [u8; 32]) -> Self {
                Self {
                    is_left: false,
                    left: #left_ty { bytes: [0u8; 32] },
                    right: #right_ty { bytes },
                }
            }
        }
    }
}

fn emit_struct_conversions(
    decl: &NominalDecl,
    descriptor_elements: Option<&[moonproof_runtime_ir::ir::StructField]>,
    typed: &TypedContractIR,
) -> Result<TokenStream> {
    let name = ident(&decl.canonical_name);

    if decl.fields.is_empty() {
        return Ok(quote! {
            impl ::std::convert::From<types::#name> for ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue {
                fn from(_: types::#name) -> Self {
                    ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Object(::std::collections::BTreeMap::new())
                }
            }
            impl ::std::convert::TryFrom<::moonproof::__codegen::runtime::runtime_ir::RuntimeValue> for types::#name {
                type Error = ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError;
                fn try_from(_: ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue) -> ::std::result::Result<Self, Self::Error> {
                    ::std::result::Result::Ok(types::#name)
                }
            }
        });
    }

    let mut field_encodes: Vec<TokenStream> = Vec::with_capacity(decl.fields.len());
    let mut field_projections: Vec<TokenStream> = Vec::with_capacity(decl.fields.len());

    for (idx, f) in decl.fields.iter().enumerate() {
        let n_id = ident(&f.name);
        let n_lit = Literal::string(&f.name);
        let field_desc = descriptor_elements
            .and_then(|elems| elems.get(idx))
            .map(|e| &e.field_type);
        // Conversion impls live OUTSIDE the `types` submodule, so
        // qualify nominal references with `types::` — including
        // nominals nested inside `Vector<N, T>` or `Tuple<...>`.
        let qualified_t = match field_desc {
            Some(desc) => render_rust_type_with(desc, Some(typed))?,
            None => qualify_field_type(&f.binding)?,
        };
        // `From<T> for RuntimeValue` and `TryFrom<RuntimeValue> for T`
        // cover primitives, `[u8; N]`, tuples of non-vectors, and
        // nominal structs/enums. Composite fields carrying `Vector<N, T>`
        // (such as `MerkleTreePath.path: [MerkleTreePathEntry; 32]`)
        // have no blanket `From<[T; N]>` impl, so emit the inline loop.
        let (enc_expr, proj_expr) = match field_desc {
            Some(desc) if contains_vector(desc) => (
                encode_call_with(desc, Some(typed))?,
                project_call_with(desc, Some(typed))?,
            ),
            _ => (
                quote! {
                    <::moonproof::__codegen::runtime::runtime_ir::RuntimeValue as ::std::convert::From<#qualified_t>>::from(x)
                },
                quote! {
                    <#qualified_t as ::std::convert::TryFrom<::moonproof::__codegen::runtime::runtime_ir::RuntimeValue>>::try_from(v)?
                },
            ),
        };

        field_encodes.push(quote! {{
            let x: #qualified_t = src.#n_id;
            __obj.insert(#n_lit.to_owned(), #enc_expr);
        }});
        field_projections.push(quote! {
            #n_id: {
                let v: ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue = __obj.remove(#n_lit).ok_or_else(||
                    ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                        format!("missing struct field `{}` for `{}`", #n_lit, stringify!(types::#name))
                    )
                )?;
                #proj_expr
            }
        });
    }

    Ok(quote! {
        impl ::std::convert::From<types::#name> for ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue {
            fn from(src: types::#name) -> Self {
                let mut __obj: ::std::collections::BTreeMap<::std::string::String, ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue> =
                    ::std::collections::BTreeMap::new();
                #( #field_encodes )*
                ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Object(__obj)
            }
        }

        impl ::std::convert::TryFrom<::moonproof::__codegen::runtime::runtime_ir::RuntimeValue> for types::#name {
            type Error = ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError;
            fn try_from(value: ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue)
                -> ::std::result::Result<Self, Self::Error>
            {
                let mut __obj = match value {
                    ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::Object(o) => o,
                    other => return ::std::result::Result::Err(
                        ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                            format!("expected Object for `{}`, got {}", stringify!(types::#name), other.type_label())
                        )
                    ),
                };
                ::std::result::Result::Ok(types::#name { #( #field_projections ),* })
            }
        }
    })
}

fn emit_enum_decl(decl: &NominalDecl) -> TokenStream {
    let name = ident(&decl.canonical_name);
    let ir_name_doc = format!(
        "Compact enum `{}` (canonical: `{}`).",
        decl.ir_name, decl.canonical_name
    );
    let variants: Vec<TokenStream> = decl
        .enum_variants
        .iter()
        .map(|v| {
            let id = ident(v);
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
    let name = ident(&decl.canonical_name);
    let enc_arms: Vec<TokenStream> = decl
        .enum_variants
        .iter()
        .map(|v| {
            let id = ident(v);
            let lit = Literal::string(v);
            quote! { types::#name::#id => ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::String(#lit.to_owned()) }
        })
        .collect();
    let proj_arms: Vec<TokenStream> = decl
        .enum_variants
        .iter()
        .map(|v| {
            let id = ident(v);
            let lit = Literal::string(v);
            quote! { #lit => ::std::result::Result::Ok(types::#name::#id) }
        })
        .collect();

    quote! {
        impl ::std::convert::From<types::#name> for ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue {
            fn from(src: types::#name) -> Self {
                match src {
                    #( #enc_arms ),*
                }
            }
        }

        impl ::std::convert::TryFrom<::moonproof::__codegen::runtime::runtime_ir::RuntimeValue> for types::#name {
            type Error = ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError;
            fn try_from(value: ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue)
                -> ::std::result::Result<Self, Self::Error>
            {
                let s = match value {
                    ::moonproof::__codegen::runtime::runtime_ir::RuntimeValue::String(s) => s,
                    other => return ::std::result::Result::Err(
                        ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                            format!("expected String for `{}`, got {}", stringify!(types::#name), other.type_label())
                        )
                    ),
                };
                match s.as_str() {
                    #( #proj_arms ),* ,
                    other => ::std::result::Result::Err(
                        ::moonproof::__codegen::runtime::runtime_ir::value::ValueProjectionError::new(
                            format!("unknown variant `{}` for `{}`", other, stringify!(types::#name))
                        )
                    ),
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

/// Render a field type qualified for use OUTSIDE the `types` submodule
/// (the conversion-impl scope). Nominal references get the `types::`
/// prefix; primitives / arrays / tuples pass through unchanged.
fn qualify_field_type(binding: &RustBinding) -> Result<TokenStream> {
    let rendered = match &binding.kind {
        BindingKind::Struct(decl) | BindingKind::Enum(decl) => {
            format!("types::{}", decl.canonical_name)
        }
        _ => binding.rendered.clone(),
    };
    let parsed = ty_from_str(&rendered)?;
    Ok(quote! { #parsed })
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
            pretty.contains("[types::MerkleTreePathEntry; 8]"),
            "expected qualified array element type in:\n{pretty}"
        );
        assert!(
            pretty.contains("RuntimeValue::Array"),
            "expected vector loop encoding/projection in:\n{pretty}"
        );
    }
}
