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

use moonproof_codegen_core::{BindingKind, NominalDecl, RustBinding, TypedContractIR};
use moonproof_runtime_ir::ir::TypeDescriptor;

use crate::rust::error::Result;
use crate::rust::naming::{ident, ty_from_str};

/// Walk the contract's descriptor table and emit one struct / enum
/// declaration + value-projection impls per unique canonical name.
/// Iteration order matches the IR's declaration order so output is
/// deterministic.
pub fn emit_types_module(typed: &TypedContractIR) -> Result<TokenStream> {
    let mut emitted_decls: BTreeSet<String> = BTreeSet::new();
    let mut emitted_impls: BTreeSet<String> = BTreeSet::new();
    let mut decl_items: Vec<TokenStream> = Vec::new();
    let mut impl_items: Vec<TokenStream> = Vec::new();

    for (descriptor_id, binding) in typed.descriptor_bindings.iter() {
        let descriptor = typed.runtime_ir.descriptors.get(descriptor_id);
        match &binding.kind {
            BindingKind::Struct(decl) => {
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
            use ::serde::{Serialize, Deserialize};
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
            pub struct #name;
        });
    }

    let mut fields = Vec::with_capacity(decl.fields.len());
    for f in &decl.fields {
        let n = ident(&f.name);
        let t = ty_from_str(field_type_path(&f.binding).as_str())?;
        fields.push(quote! { pub #n: #t });
    }

    Ok(quote! {
        #[doc = #ir_name_doc]
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    let name = ident(&decl.canonical_name);

    if decl.fields.is_empty() {
        return Ok(quote! {
            impl ::std::convert::From<types::#name> for ::moonproof_runtime::runtime_ir::RuntimeValue {
                fn from(_: types::#name) -> Self {
                    ::moonproof_runtime::runtime_ir::RuntimeValue::Object(::std::collections::BTreeMap::new())
                }
            }
            impl ::std::convert::TryFrom<::moonproof_runtime::runtime_ir::RuntimeValue> for types::#name {
                type Error = ::moonproof_runtime::runtime_ir::value::ValueProjectionError;
                fn try_from(_: ::moonproof_runtime::runtime_ir::RuntimeValue) -> ::std::result::Result<Self, Self::Error> {
                    ::std::result::Result::Ok(types::#name)
                }
            }
        });
    }

    let mut field_encodes: Vec<TokenStream> = Vec::with_capacity(decl.fields.len());
    let mut field_projections: Vec<TokenStream> = Vec::with_capacity(decl.fields.len());

    let _ = descriptor_elements;
    let _ = typed;

    for f in &decl.fields {
        let n_id = ident(&f.name);
        let n_lit = Literal::string(&f.name);
        // Conversion impls live OUTSIDE the `types` submodule, so
        // qualify nominal references with `types::`.
        let qualified_t = qualify_field_type(&f.binding)?;
        // Pure trait calls — `From<T> for RuntimeValue` and
        // `TryFrom<RuntimeValue> for T` cover every primitive,
        // `[u8; N]`, tuple, and (via decls-emitted impls) every
        // nominal struct/enum.
        let enc_expr = quote! {
            <::moonproof_runtime::runtime_ir::RuntimeValue as ::std::convert::From<#qualified_t>>::from(x)
        };
        let proj_expr = quote! {
            <#qualified_t as ::std::convert::TryFrom<::moonproof_runtime::runtime_ir::RuntimeValue>>::try_from(v)?
        };

        field_encodes.push(quote! {{
            let x: #qualified_t = src.#n_id;
            __obj.insert(#n_lit.to_owned(), #enc_expr);
        }});
        field_projections.push(quote! {
            #n_id: {
                let v: ::moonproof_runtime::runtime_ir::RuntimeValue = __obj.remove(#n_lit).ok_or_else(||
                    ::moonproof_runtime::runtime_ir::value::ValueProjectionError::new(
                        format!("missing struct field `{}` for `{}`", #n_lit, stringify!(types::#name))
                    )
                )?;
                #proj_expr
            }
        });
    }

    Ok(quote! {
        impl ::std::convert::From<types::#name> for ::moonproof_runtime::runtime_ir::RuntimeValue {
            fn from(src: types::#name) -> Self {
                let mut __obj: ::std::collections::BTreeMap<::std::string::String, ::moonproof_runtime::runtime_ir::RuntimeValue> =
                    ::std::collections::BTreeMap::new();
                #( #field_encodes )*
                ::moonproof_runtime::runtime_ir::RuntimeValue::Object(__obj)
            }
        }

        impl ::std::convert::TryFrom<::moonproof_runtime::runtime_ir::RuntimeValue> for types::#name {
            type Error = ::moonproof_runtime::runtime_ir::value::ValueProjectionError;
            fn try_from(value: ::moonproof_runtime::runtime_ir::RuntimeValue)
                -> ::std::result::Result<Self, Self::Error>
            {
                let mut __obj = match value {
                    ::moonproof_runtime::runtime_ir::RuntimeValue::Object(o) => o,
                    other => return ::std::result::Result::Err(
                        ::moonproof_runtime::runtime_ir::value::ValueProjectionError::new(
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
            quote! { types::#name::#id => ::moonproof_runtime::runtime_ir::RuntimeValue::String(#lit.to_owned()) }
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
        impl ::std::convert::From<types::#name> for ::moonproof_runtime::runtime_ir::RuntimeValue {
            fn from(src: types::#name) -> Self {
                match src {
                    #( #enc_arms ),*
                }
            }
        }

        impl ::std::convert::TryFrom<::moonproof_runtime::runtime_ir::RuntimeValue> for types::#name {
            type Error = ::moonproof_runtime::runtime_ir::value::ValueProjectionError;
            fn try_from(value: ::moonproof_runtime::runtime_ir::RuntimeValue)
                -> ::std::result::Result<Self, Self::Error>
            {
                let s = match value {
                    ::moonproof_runtime::runtime_ir::RuntimeValue::String(s) => s,
                    other => return ::std::result::Result::Err(
                        ::moonproof_runtime::runtime_ir::value::ValueProjectionError::new(
                            format!("expected String for `{}`, got {}", stringify!(types::#name), other.type_label())
                        )
                    ),
                };
                match s.as_str() {
                    #( #proj_arms ),* ,
                    other => ::std::result::Result::Err(
                        ::moonproof_runtime::runtime_ir::value::ValueProjectionError::new(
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
}
