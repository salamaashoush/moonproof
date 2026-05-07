//! Per-descriptor projection / encoding helpers used by [`super::surface`]
//! and [`super::decls`]. Walks a [`TypeDescriptor`] at **codegen time**
//! and yields three token streams:
//!
//! - `rust_type` — the Rust type the binding surface uses.
//! - `project_expr` — projects an in-scope `v: RuntimeValue` into
//!   `rust_type` (returns the typed value or `Err(ValueProjectionError)`).
//! - `encode_expr` — encodes an in-scope `x: rust_type` back into
//!   [`RuntimeValue`].
//!
//! Per the rule "audit before deciding": atom decoding lives in
//! `moonproof_runtime::walker` (which delegates to
//! `crate::ir::descriptor`). This module **does not** walk atoms.
//! For primitives it emits trivial `(x).into()` / `try_into()` calls
//! resolving to the [`From`] / [`TryFrom`] impls on
//! [`moonproof_runtime_ir::RuntimeValue`]. For descriptor-driven
//! special cases (Bytes / Field / Opaque<Uint8Array> use the
//! hex-string convention `runtime::ir::descriptor` emits; Vector and
//! Tuple compose recursively) it emits short inline shapes. Nominal
//! types (Struct / Enum) defer to per-type
//! `impl From<types::Foo> for RuntimeValue` /
//! `impl TryFrom<RuntimeValue> for types::Foo` that
//! [`super::decls`] generates.

use proc_macro2::{Literal, TokenStream};
use quote::quote;

use moonproof_codegen_core::TypedContractIR;
use moonproof_runtime_ir::ir::{IntLit, TypeDescriptor};

use crate::rust::error::{Result, RustEmitError};
use crate::rust::naming::{ident, ty_from_str};

#[derive(Debug, Clone)]
pub struct DescriptorWalk {
    pub rust_type: TokenStream,
    pub project_expr: TokenStream,
    pub encode_expr: TokenStream,
}

pub fn walk_descriptor(d: &TypeDescriptor, typed: &TypedContractIR) -> Result<DescriptorWalk> {
    match d {
        TypeDescriptor::Boolean => Ok(DescriptorWalk {
            rust_type: quote! { bool },
            project_expr: quote! { <bool as ::std::convert::TryFrom<::moonproof_runtime_ir::RuntimeValue>>::try_from(v)? },
            encode_expr: quote! { <::moonproof_runtime_ir::RuntimeValue as ::std::convert::From<bool>>::from(x) },
        }),
        TypeDescriptor::Counter => Ok(DescriptorWalk {
            rust_type: quote! { u64 },
            project_expr: quote! { <u64 as ::std::convert::TryFrom<::moonproof_runtime_ir::RuntimeValue>>::try_from(v)? },
            encode_expr: quote! { <::moonproof_runtime_ir::RuntimeValue as ::std::convert::From<u64>>::from(x) },
        }),
        TypeDescriptor::Field => Ok(DescriptorWalk {
            rust_type: quote! { [u8; 32] },
            project_expr: hex_string_to_array(32),
            encode_expr: hex_array_to_string(),
        }),
        TypeDescriptor::Uint {
            maxval,
            alignment_bytes: _,
        } => {
            let rust_ty = pick_uint_type(maxval)?;
            let rust_ty_tokens = ty_from_str(rust_ty)?;
            Ok(DescriptorWalk {
                rust_type: quote! { #rust_ty_tokens },
                project_expr: quote! {
                    <#rust_ty_tokens as ::std::convert::TryFrom<::moonproof_runtime_ir::RuntimeValue>>::try_from(v)?
                },
                encode_expr: quote! {
                    <::moonproof_runtime_ir::RuntimeValue as ::std::convert::From<#rust_ty_tokens>>::from(x)
                },
            })
        }
        TypeDescriptor::Bytes { length } => {
            let len_lit = Literal::u64_unsuffixed(u64::from(*length));
            Ok(DescriptorWalk {
                rust_type: quote! { [u8; #len_lit] },
                project_expr: hex_string_to_array(*length),
                encode_expr: hex_array_to_string(),
            })
        }
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => Ok(DescriptorWalk {
                rust_type: quote! { ::std::string::String },
                project_expr: quote! {
                    <::std::string::String as ::std::convert::TryFrom<::moonproof_runtime_ir::RuntimeValue>>::try_from(v)?
                },
                encode_expr: quote! {
                    <::moonproof_runtime_ir::RuntimeValue as ::std::convert::From<::std::string::String>>::from(x)
                },
            }),
            "Uint8Array" => Ok(DescriptorWalk {
                rust_type: quote! { ::std::vec::Vec<u8> },
                project_expr: quote! {{
                    let __s = <::std::string::String as ::std::convert::TryFrom<::moonproof_runtime_ir::RuntimeValue>>::try_from(v)?;
                    ::moonproof_runtime::hex::decode(&__s).map_err(|e| ::moonproof_runtime_ir::value::ValueProjectionError::new(
                        format!("Opaque<Uint8Array> hex decode: {e}")
                    ))?
                }},
                encode_expr: quote! { ::moonproof_runtime_ir::RuntimeValue::String(::moonproof_runtime::hex::encode(&x)) },
            }),
            other => Err(RustEmitError::Core(
                moonproof_codegen_core::CodegenError::UnsupportedOpaque {
                    ts_type: other.to_owned(),
                },
            )),
        },
        TypeDescriptor::Vector { length, elt_type } => {
            let inner = walk_descriptor(elt_type, typed)?;
            let inner_ty = &inner.rust_type;
            let inner_proj = &inner.project_expr;
            let inner_enc = &inner.encode_expr;
            let len_lit = Literal::u64_unsuffixed(u64::from(*length));
            let len_usize_lit = Literal::usize_unsuffixed(*length as usize);
            Ok(DescriptorWalk {
                rust_type: quote! { [#inner_ty; #len_lit] },
                project_expr: quote! {{
                    let __arr_v = match v {
                        ::moonproof_runtime_ir::RuntimeValue::Array(a) => a,
                        other => return ::std::result::Result::Err(
                            ::moonproof_runtime_ir::value::ValueProjectionError::new(
                                format!("expected Vector array, got {}", other.type_label())
                            )
                        ),
                    };
                    if __arr_v.len() != #len_usize_lit {
                        return ::std::result::Result::Err(
                            ::moonproof_runtime_ir::value::ValueProjectionError::new(
                                format!("Vector expected {} elements, got {}", #len_usize_lit, __arr_v.len())
                            )
                        );
                    }
                    let mut __vec: ::std::vec::Vec<#inner_ty> = ::std::vec::Vec::with_capacity(#len_usize_lit);
                    for __child in __arr_v {
                        let v: ::moonproof_runtime_ir::RuntimeValue = __child;
                        __vec.push(#inner_proj);
                    }
                    let __arr: [#inner_ty; #len_lit] = __vec.try_into().map_err(|_| {
                        ::moonproof_runtime_ir::value::ValueProjectionError::new(
                            "Vector length mismatch after projection".to_owned()
                        )
                    })?;
                    __arr
                }},
                encode_expr: quote! {{
                    let __src: [#inner_ty; #len_lit] = x;
                    let mut __out: ::std::vec::Vec<::moonproof_runtime_ir::RuntimeValue> =
                        ::std::vec::Vec::with_capacity(#len_usize_lit);
                    for x in __src {
                        __out.push(#inner_enc);
                    }
                    ::moonproof_runtime_ir::RuntimeValue::Array(__out)
                }},
            })
        }
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                return Ok(DescriptorWalk {
                    rust_type: quote! { () },
                    project_expr: quote! { () },
                    encode_expr: quote! { ::moonproof_runtime_ir::RuntimeValue::Array(::std::vec::Vec::new()) },
                });
            }
            let walks: Vec<DescriptorWalk> = types
                .iter()
                .map(|t| walk_descriptor(t, typed))
                .collect::<Result<_>>()?;
            let arity_lit = Literal::usize_unsuffixed(types.len());
            let tys: Vec<&TokenStream> = walks.iter().map(|w| &w.rust_type).collect();
            let elem_projs: Vec<TokenStream> = walks
                .iter()
                .enumerate()
                .map(|(i, w)| {
                    let i_lit = Literal::usize_unsuffixed(i);
                    let proj = &w.project_expr;
                    quote! {{
                        let v: ::moonproof_runtime_ir::RuntimeValue = ::std::mem::take(&mut __arr_v[#i_lit]);
                        #proj
                    }}
                })
                .collect();
            let elem_encodes: Vec<TokenStream> = walks
                .iter()
                .enumerate()
                .map(|(i, w)| {
                    let i_lit = syn::Index::from(i);
                    let inner_enc = &w.encode_expr;
                    let inner_ty = &w.rust_type;
                    quote! {{
                        let x: #inner_ty = __src.#i_lit;
                        #inner_enc
                    }}
                })
                .collect();
            Ok(DescriptorWalk {
                rust_type: quote! { ( #( #tys ),* , ) },
                project_expr: quote! {{
                    let mut __arr_v = match v {
                        ::moonproof_runtime_ir::RuntimeValue::Array(a) => a,
                        other => return ::std::result::Result::Err(
                            ::moonproof_runtime_ir::value::ValueProjectionError::new(
                                format!("expected Tuple array, got {}", other.type_label())
                            )
                        ),
                    };
                    if __arr_v.len() != #arity_lit {
                        return ::std::result::Result::Err(
                            ::moonproof_runtime_ir::value::ValueProjectionError::new(
                                format!("Tuple expected {} elements, got {}", #arity_lit, __arr_v.len())
                            )
                        );
                    }
                    ( #( #elem_projs ),* , )
                }},
                encode_expr: quote! {{
                    let __src: ( #( #tys ),* , ) = x;
                    ::moonproof_runtime_ir::RuntimeValue::Array(::std::vec![ #( #elem_encodes ),* ])
                }},
            })
        }
        TypeDescriptor::Struct { name, .. } | TypeDescriptor::Enum { name, .. } => {
            let table = moonproof_codegen_core::TypesTable::load();
            let mut resolver = moonproof_codegen_core::Resolver::new(&table);
            let binding = resolver
                .resolve("ledger", d)
                .map_err(RustEmitError::Core)?;
            let canonical = match binding.kind {
                moonproof_codegen_core::BindingKind::Struct(decl) => decl.canonical_name,
                moonproof_codegen_core::BindingKind::Enum(decl) => decl.canonical_name,
                _ => name.clone(),
            };
            let canonical_id = ident(&canonical);
            Ok(DescriptorWalk {
                rust_type: quote! { types::#canonical_id },
                project_expr: quote! {
                    <types::#canonical_id as ::std::convert::TryFrom<::moonproof_runtime_ir::RuntimeValue>>::try_from(v)?
                },
                encode_expr: quote! {
                    <::moonproof_runtime_ir::RuntimeValue as ::std::convert::From<types::#canonical_id>>::from(x)
                },
            })
        }
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => {
            walk_descriptor(of, typed)
        }
        TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Contract { .. } => Err(RustEmitError::UnsupportedDescriptorInWalk {
            variant: descriptor_kind(d),
        }),
    }
}

fn hex_string_to_array(length: u32) -> TokenStream {
    let len_lit = Literal::u64_unsuffixed(u64::from(length));
    let len_usize = length as usize;
    let len_usize_lit = Literal::usize_unsuffixed(len_usize);
    quote! {{
        let __s = <::std::string::String as ::std::convert::TryFrom<::moonproof_runtime_ir::RuntimeValue>>::try_from(v)?;
        let __b = ::moonproof_runtime::hex::decode(&__s).map_err(|e| {
            ::moonproof_runtime_ir::value::ValueProjectionError::new(
                format!("hex decode for Bytes<{}>: {}", #len_usize_lit, e)
            )
        })?;
        let __arr: [u8; #len_lit] = __b.as_slice().try_into().map_err(|_| {
            ::moonproof_runtime_ir::value::ValueProjectionError::new(
                format!("hex decoded to {} bytes, expected {}", __b.len(), #len_usize_lit)
            )
        })?;
        __arr
    }}
}

fn hex_array_to_string() -> TokenStream {
    quote! { ::moonproof_runtime_ir::RuntimeValue::String(::moonproof_runtime::hex::encode(&x)) }
}

fn descriptor_kind(d: &TypeDescriptor) -> &'static str {
    match d {
        TypeDescriptor::Map { .. } => "Map",
        TypeDescriptor::Set { .. } => "Set",
        TypeDescriptor::List { .. } => "List",
        TypeDescriptor::MerkleTree { .. } => "MerkleTree",
        TypeDescriptor::HistoricMerkleTree { .. } => "HistoricMerkleTree",
        TypeDescriptor::Contract { .. } => "Contract",
        _ => "?",
    }
}

fn pick_uint_type(maxval: &IntLit) -> Result<&'static str> {
    let table = moonproof_codegen_core::TypesTable::load();
    for rung in &table.uint_ladder {
        let max: IntLit = rung
            .max
            .parse::<ethnum::I256>()
            .map_or(IntLit::ZERO, IntLit);
        if maxval.0 <= max.0 {
            return Ok(match rung.rust.as_str() {
                "u8" => "u8",
                "u16" => "u16",
                "u32" => "u32",
                "u64" => "u64",
                "u128" => "u128",
                other => return Err(RustEmitError::Core(
                    moonproof_codegen_core::CodegenError::Other(format!(
                        "unknown uint rung `{other}` in types.toml"
                    )),
                )),
            });
        }
    }
    Err(RustEmitError::Core(
        moonproof_codegen_core::CodegenError::UintOutOfRange {
            maxval: maxval.to_string(),
        },
    ))
}
