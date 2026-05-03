//! Descriptor walker that turns a [`TypeDescriptor`] into a paired
//! `(rust_type, decode_expr)`. Used by [`super::surface`] when
//! emitting typed ledger readers — the decoder is inlined per field
//! so the generated source contains zero descriptor dispatch at
//! runtime; the walk happens once at codegen time.
//!
//! Each `decode_expr` consumes some atoms from a borrowed
//! [`AtomCursor`] in scope as `cur`. Composite shapes (Struct,
//! Tuple, Vector, Enum) compose their children's expressions.

use proc_macro2::{Literal, TokenStream};
use quote::quote;

use moonproof_codegen_core::TypedContractIR;
use moonproof_runtime_ir::ir::{IntLit, TypeDescriptor};

use crate::rust::error::{Result, RustEmitError};
use crate::rust::naming::{ident, ty_from_str};

/// Result of walking one descriptor: the Rust type expression of the
/// decoded value + an expression that produces a value of that type
/// when evaluated against an in-scope `cur: &mut AtomCursor`.
#[derive(Debug, Clone)]
pub struct DescriptorWalk {
    pub rust_type: TokenStream,
    pub decode_expr: TokenStream,
}

/// Recursively walk `d` and emit the typed-decode plan. `typed`
/// resolves nominal struct/enum names to their canonical
/// `types::Foo` paths.
pub fn walk_descriptor(d: &TypeDescriptor, typed: &TypedContractIR) -> Result<DescriptorWalk> {
    match d {
        TypeDescriptor::Boolean => Ok(DescriptorWalk {
            rust_type: quote! { bool },
            decode_expr: quote! { cur.decode_bool()? },
        }),
        TypeDescriptor::Counter => Ok(DescriptorWalk {
            rust_type: quote! { u64 },
            decode_expr: quote! { cur.decode_uint::<u64>(8)? },
        }),
        TypeDescriptor::Field => Ok(DescriptorWalk {
            rust_type: quote! { [u8; 32] },
            decode_expr: quote! { cur.decode_field()? },
        }),
        TypeDescriptor::Uint {
            maxval,
            alignment_bytes,
        } => {
            let rust_ty = pick_uint_type(maxval)?;
            let rust_ty_tokens = ty_from_str(rust_ty)?;
            let byte_len = uint_byte_len(maxval, alignment_bytes.as_ref());
            let byte_len_lit = Literal::usize_unsuffixed(byte_len);
            Ok(DescriptorWalk {
                rust_type: quote! { #rust_ty_tokens },
                decode_expr: quote! { cur.decode_uint::<#rust_ty_tokens>(#byte_len_lit)? },
            })
        }
        TypeDescriptor::Bytes { length } => {
            let len_lit = Literal::u64_unsuffixed(u64::from(*length));
            Ok(DescriptorWalk {
                rust_type: quote! { [u8; #len_lit] },
                decode_expr: quote! { cur.decode_bytes::<#len_lit>()? },
            })
        }
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => Ok(DescriptorWalk {
                rust_type: quote! { ::std::string::String },
                decode_expr: quote! { cur.decode_opaque_string()? },
            }),
            "Uint8Array" => Ok(DescriptorWalk {
                rust_type: quote! { ::std::vec::Vec<u8> },
                decode_expr: quote! { cur.decode_opaque_bytes()? },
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
            let inner_expr = &inner.decode_expr;
            let len_lit = Literal::u64_unsuffixed(u64::from(*length));
            let len_usize = *length as usize;
            let len_usize_lit = Literal::usize_unsuffixed(len_usize);
            Ok(DescriptorWalk {
                rust_type: quote! { [#inner_ty; #len_lit] },
                decode_expr: quote! {{
                    let mut __vec: ::std::vec::Vec<#inner_ty> =
                        ::std::vec::Vec::with_capacity(#len_usize_lit);
                    for _ in 0..#len_usize_lit {
                        __vec.push(#inner_expr);
                    }
                    let __arr: [#inner_ty; #len_lit] = __vec.try_into().map_err(|_| {
                        ::moonproof_codegen_rust_rt::DecodeError::new(
                            "Vector length mismatch after decoding".to_owned(),
                        )
                    })?;
                    __arr
                }},
            })
        }
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                return Ok(DescriptorWalk {
                    rust_type: quote! { () },
                    decode_expr: quote! { () },
                });
            }
            let walks: Vec<DescriptorWalk> = types
                .iter()
                .map(|t| walk_descriptor(t, typed))
                .collect::<Result<_>>()?;
            let tys = walks.iter().map(|w| &w.rust_type);
            let exprs = walks.iter().map(|w| &w.decode_expr);
            Ok(DescriptorWalk {
                rust_type: quote! { ( #( #tys ),* , ) },
                decode_expr: quote! { ( #( #exprs ),* , ) },
            })
        }
        TypeDescriptor::Struct { name, elements } => {
            // Resolve the canonical nominal name through the same
            // resolver `surface::render_arg_type` uses so emitted
            // decoders point at the right `types::Foo`.
            let table = moonproof_codegen_core::TypesTable::load();
            let mut resolver = moonproof_codegen_core::Resolver::new(&table);
            let binding = resolver
                .resolve("ledger", d)
                .map_err(RustEmitError::Core)?;
            let canonical = match binding.kind {
                moonproof_codegen_core::BindingKind::Struct(decl) => decl.canonical_name,
                _ => name.clone(),
            };
            let canonical_id = ident(&canonical);
            let mut field_inits = Vec::with_capacity(elements.len());
            for f in elements {
                let n = ident(&moonproof_codegen_core::safe_ident(&f.name));
                let inner = walk_descriptor(&f.field_type, typed)?;
                let expr = inner.decode_expr;
                field_inits.push(quote! { #n: #expr });
            }
            Ok(DescriptorWalk {
                rust_type: quote! { types::#canonical_id },
                decode_expr: quote! { types::#canonical_id { #( #field_inits ),* } },
            })
        }
        TypeDescriptor::Enum { name, elements } => {
            let table = moonproof_codegen_core::TypesTable::load();
            let mut resolver = moonproof_codegen_core::Resolver::new(&table);
            let binding = resolver
                .resolve("ledger", d)
                .map_err(RustEmitError::Core)?;
            let canonical = match binding.kind {
                moonproof_codegen_core::BindingKind::Enum(decl) => decl.canonical_name,
                _ => name.clone(),
            };
            let canonical_id = ident(&canonical);
            let max_value: u32 = elements
                .len()
                .saturating_sub(1)
                .try_into()
                .map_err(|_| RustEmitError::Core(moonproof_codegen_core::CodegenError::Other(
                    format!("enum `{name}` has too many variants for u32 discriminant"),
                )))?;
            let max_lit = Literal::u32_unsuffixed(max_value);
            let arms = elements.iter().enumerate().map(|(i, v)| {
                let idx_lit = Literal::u32_unsuffixed(i as u32);
                let var_id = ident(v);
                quote! { #idx_lit => types::#canonical_id::#var_id, }
            });
            // Discriminant byte-width: smallest power-of-two big enough
            // to hold the max index. compactc emits 1 byte for ≤256
            // variants which covers every contract we've seen.
            let byte_len = if elements.len() <= 256 {
                1usize
            } else if elements.len() <= 65536 {
                2
            } else {
                4
            };
            let byte_len_lit = Literal::usize_unsuffixed(byte_len);
            Ok(DescriptorWalk {
                rust_type: quote! { types::#canonical_id },
                decode_expr: quote! {{
                    let __idx = cur.decode_enum_index(#byte_len_lit, #max_lit)?;
                    match __idx {
                        #( #arms )*
                        _ => unreachable!("decode_enum_index bounds-checked the discriminant"),
                    }
                }},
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

fn uint_byte_len(maxval: &IntLit, alignment_bytes: Option<&u32>) -> usize {
    if let Some(b) = alignment_bytes {
        return *b as usize;
    }
    // Mirror `CompactTypeUnsignedInteger` upstream: byte_len is the
    // smallest byte count covering the maxval.
    let n = maxval.0;
    let zero = ethnum::I256::from(0u8);
    if n == zero {
        return 1;
    }
    let mut bytes = 0usize;
    let mut cap = ethnum::I256::from(1u8);
    while cap <= n {
        cap = cap.saturating_mul(ethnum::I256::from(256u32));
        bytes += 1;
        if bytes >= 16 {
            return 16;
        }
    }
    bytes
}
