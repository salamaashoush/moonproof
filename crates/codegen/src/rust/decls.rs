//! Sibling-type declarations — every nominal `Struct` / `Enum`
//! descriptor referenced by the contract surfaces here as a
//! standalone Rust item.
//!
//! Lives inside `pub mod types { ... }` in the generated module to
//! sidestep collisions with crate-root types like
//! `moonproof_runtime::ContractAddress`.

use std::collections::BTreeSet;

use proc_macro2::TokenStream;
use quote::quote;

use moonproof_codegen_core::{BindingKind, NominalDecl, RustBinding, TypedContractIR};

use crate::rust::error::Result;
use crate::rust::naming::{ident, ty_from_str};

/// Walk the contract's descriptor table and emit one struct / enum
/// declaration per unique canonical name.  Iteration order matches
/// the IR's declaration order so output is deterministic.
pub fn emit_types_module(typed: &TypedContractIR) -> Result<TokenStream> {
    let mut emitted: BTreeSet<String> = BTreeSet::new();
    let mut items: Vec<TokenStream> = Vec::new();

    for binding in typed.descriptor_bindings.values() {
        if let Some(ts) = emit_for_binding(binding, &mut emitted)? {
            items.push(ts);
        }
    }
    Ok(quote! {
        #[doc = "Compact struct/enum types declared by the contract."]
        #[doc = "Lives in a submodule to avoid colliding with runtime types."]
        pub mod types {
            use ::serde::{Serialize, Deserialize};
            #( #items )*
        }
    })
}

fn emit_for_binding(
    binding: &RustBinding,
    emitted: &mut BTreeSet<String>,
) -> Result<Option<TokenStream>> {
    match &binding.kind {
        BindingKind::Struct(decl) => {
            if emitted.insert(decl.canonical_name.clone()) {
                Ok(Some(emit_struct(decl)?))
            } else {
                Ok(None)
            }
        }
        BindingKind::Enum(decl) => {
            if emitted.insert(decl.canonical_name.clone()) {
                Ok(Some(emit_enum(decl)))
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}

fn emit_struct(decl: &NominalDecl) -> Result<TokenStream> {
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

fn emit_enum(decl: &NominalDecl) -> TokenStream {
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
        let s = emit_struct(&decl).unwrap();
        let pretty = prettyplease::unparse(&syn::parse2(quote! { mod m { #s } }).unwrap());
        assert!(pretty.contains("pub struct Either"));
        assert!(pretty.contains("pub is_left: bool"));
        assert!(pretty.contains("pub left: [u8; 32]"));
    }
}
