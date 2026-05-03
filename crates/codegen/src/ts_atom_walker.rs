//! Descriptor walker for the TypeScript emitter — turns a
//! [`TypeDescriptor`] into a paired `(ts_type, decode_expr)`.
//!
//! Mirrors `crates/codegen/src/rust/atom_walker.rs`. Each
//! `decode_expr` consumes some atoms from an in-scope `cur:
//! AtomCursor` and produces a value of `ts_type`. The walk happens
//! once at codegen time; emitted TS contains zero descriptor
//! dispatch.

use moonproof_runtime_ir::ir::{IntLit, TypeDescriptor};

use crate::ts::descriptor_ts;
use crate::ts::TsEmitError;

pub type Result<T> = std::result::Result<T, TsEmitError>;

#[derive(Debug, Clone)]
pub struct DescriptorWalkTs {
    pub ts_type: String,
    pub decode_expr: String,
}

pub fn walk_descriptor(d: &TypeDescriptor) -> Result<DescriptorWalkTs> {
    match d {
        TypeDescriptor::Boolean => Ok(DescriptorWalkTs {
            ts_type: "boolean".into(),
            decode_expr: "cur.decodeBool()".into(),
        }),
        TypeDescriptor::Counter => Ok(DescriptorWalkTs {
            // bigint matches midnight-js's Counter exposure.
            ts_type: "bigint".into(),
            decode_expr: "cur.decodeUint(8)".into(),
        }),
        TypeDescriptor::Field => Ok(DescriptorWalkTs {
            ts_type: "Uint8Array".into(),
            decode_expr: "cur.decodeField()".into(),
        }),
        TypeDescriptor::Uint {
            maxval,
            alignment_bytes,
        } => {
            let byte_len = uint_byte_len(maxval, alignment_bytes.as_ref());
            Ok(DescriptorWalkTs {
                ts_type: "bigint".into(),
                decode_expr: format!("cur.decodeUint({byte_len})"),
            })
        }
        TypeDescriptor::Bytes { length } => Ok(DescriptorWalkTs {
            ts_type: "Uint8Array".into(),
            decode_expr: format!("cur.decodeBytes({length})"),
        }),
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => Ok(DescriptorWalkTs {
                ts_type: "string".into(),
                decode_expr: "cur.decodeOpaqueString()".into(),
            }),
            "Uint8Array" => Ok(DescriptorWalkTs {
                ts_type: "Uint8Array".into(),
                decode_expr: "cur.decodeOpaqueBytes()".into(),
            }),
            other => Err(TsEmitError::Render(format!(
                "unsupported Opaque<{other}> at the codegen-ts boundary"
            ))),
        },
        TypeDescriptor::Vector { length, elt_type } => {
            let inner = walk_descriptor(elt_type)?;
            // The IIFE keeps `cur` advancing in declaration order
            // without leaking an inner `i` to the surrounding scope.
            let expr = format!(
                "(() => {{ const __out: {inner_ty}[] = []; for (let __i = 0; __i < {length}; __i++) {{ __out.push({inner_expr}); }} return __out; }})()",
                inner_ty = inner.ts_type,
                inner_expr = inner.decode_expr,
                length = length,
            );
            Ok(DescriptorWalkTs {
                ts_type: format!("{}[]", inner.ts_type),
                decode_expr: expr,
            })
        }
        TypeDescriptor::Tuple { types } => {
            if types.is_empty() {
                return Ok(DescriptorWalkTs {
                    ts_type: "[]".into(),
                    decode_expr: "[]".into(),
                });
            }
            let walks: Vec<DescriptorWalkTs> = types
                .iter()
                .map(walk_descriptor)
                .collect::<Result<_>>()?;
            let tys = walks
                .iter()
                .map(|w| w.ts_type.clone())
                .collect::<Vec<_>>()
                .join(", ");
            let exprs = walks
                .iter()
                .map(|w| w.decode_expr.clone())
                .collect::<Vec<_>>()
                .join(", ");
            Ok(DescriptorWalkTs {
                ts_type: format!("[{tys}]"),
                decode_expr: format!("[{exprs}]"),
            })
        }
        TypeDescriptor::Struct { name, elements } => {
            let ts_ty = name.clone();
            let mut field_inits = Vec::with_capacity(elements.len());
            for f in elements {
                let inner = walk_descriptor(&f.field_type)?;
                field_inits.push(format!("{}: {}", f.name, inner.decode_expr));
            }
            Ok(DescriptorWalkTs {
                ts_type: ts_ty,
                decode_expr: format!("{{ {} }}", field_inits.join(", ")),
            })
        }
        TypeDescriptor::Enum { name, elements } => {
            let max_value = elements.len().saturating_sub(1);
            let byte_len = if elements.len() <= 256 {
                1usize
            } else if elements.len() <= 65_536 {
                2
            } else {
                4
            };
            let arms = elements
                .iter()
                .enumerate()
                .map(|(i, v)| format!("case {i}: return \"{v}\" as const;"))
                .collect::<Vec<_>>()
                .join(" ");
            Ok(DescriptorWalkTs {
                ts_type: name.clone(),
                decode_expr: format!(
                    "(() => {{ const __idx = cur.decodeEnumIndex({byte_len}, {max_value}); switch (__idx) {{ {arms} default: throw new Error(`enum index out of range: ${{__idx}}`); }} }})()"
                ),
            })
        }
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => walk_descriptor(of),
        TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Contract { .. } => Err(TsEmitError::Render(format!(
            "atom-walker hit storage-shape descriptor `{}` inside a Cell — \
             not legal nesting",
            descriptor_ts(d),
        ))),
    }
}

fn uint_byte_len(maxval: &IntLit, alignment_bytes: Option<&u32>) -> usize {
    if let Some(b) = alignment_bytes {
        return *b as usize;
    }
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
