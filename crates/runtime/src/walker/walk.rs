//! Unified descriptor walker. Single source of truth for converting
//! atom-buffer reads into [`RuntimeValue`]. Replaces the per-language
//! atom walkers that used to live in `codegen-rust-rt`,
//! `codegen-ts-rt`, and per-emitter inline walkers under
//! `crates/codegen/src/{rust,ts}/atom_walker.rs`.
//!
//! Generated code (Rust, TypeScript via napi/wasm, Swift/Python/etc
//! via uniffi) calls into [`walk`] / [`walk_cell`] / [`walk_map`] /
//! etc. and projects the resulting [`RuntimeValue`] into language-
//! idiomatic typed shapes.

use std::collections::BTreeMap;

use ethnum::I256;
use moonproof_runtime_ir::ir::{IntLit, TypeDescriptor};
use moonproof_runtime_ir::value::RuntimeValue;

use super::atoms::AtomCursor;
use super::error::{DecodeError, DecodeResult};
use crate::ledger::{AtomBuffer, HistoricMerkleTreeSnapshot, MerkleTreeSnapshot};

/// Recursively walk `d` against `cur`, consuming atoms in declaration
/// order, and emit the typed [`RuntimeValue`].
///
/// Storage-shape descriptors (Map / Set / List / MerkleTree /
/// HistoricMerkleTree / Contract) are not atom-shaped — call the
/// corresponding `walk_<shape>` helper instead.
pub fn walk(d: &TypeDescriptor, cur: &mut AtomCursor) -> DecodeResult<RuntimeValue> {
    match d {
        TypeDescriptor::Boolean => Ok(RuntimeValue::Bool(cur.decode_bool()?)),
        TypeDescriptor::Counter => {
            let n = cur.decode_uint_u128(8)?;
            Ok(RuntimeValue::Int(i128::try_from(n).map_err(|_| {
                DecodeError::new(format!("Counter value {n} exceeds i128 range"))
            })?))
        }
        TypeDescriptor::Field => Ok(RuntimeValue::Bytes(cur.decode_field()?.to_vec())),
        TypeDescriptor::Uint {
            maxval,
            alignment_bytes,
        } => {
            let byte_len = uint_byte_len(maxval, alignment_bytes.as_ref());
            let n = cur.decode_uint_u128(byte_len)?;
            Ok(RuntimeValue::Int(i128::try_from(n).map_err(|_| {
                DecodeError::new(format!("Uint value {n} exceeds i128 range"))
            })?))
        }
        TypeDescriptor::Bytes { length } => {
            Ok(RuntimeValue::Bytes(cur.decode_bytes_n(*length as usize)?))
        }
        TypeDescriptor::Opaque { ts_type } => match ts_type.as_str() {
            "string" => Ok(RuntimeValue::String(cur.decode_opaque_string()?)),
            "Uint8Array" => Ok(RuntimeValue::Bytes(cur.decode_opaque_bytes()?)),
            other => Err(DecodeError::new(format!(
                "unsupported Opaque<tsType=`{other}`>"
            ))),
        },
        TypeDescriptor::Vector { length, elt_type } => {
            let n = *length as usize;
            let mut arr = Vec::with_capacity(n);
            for _ in 0..n {
                arr.push(walk(elt_type, cur)?);
            }
            Ok(RuntimeValue::Array(arr))
        }
        TypeDescriptor::Tuple { types } => {
            let mut arr = Vec::with_capacity(types.len());
            for t in types {
                arr.push(walk(t, cur)?);
            }
            Ok(RuntimeValue::Array(arr))
        }
        TypeDescriptor::Struct { elements, .. } => {
            let mut obj = BTreeMap::new();
            for f in elements {
                obj.insert(f.name.clone(), walk(&f.field_type, cur)?);
            }
            Ok(RuntimeValue::Object(obj))
        }
        TypeDescriptor::Enum { name, elements } => {
            let max_value: u32 = elements.len().saturating_sub(1).try_into().map_err(|_| {
                DecodeError::new(format!(
                    "enum `{name}` has too many variants for u32 discriminant"
                ))
            })?;
            let byte_len = if elements.len() <= 256 {
                1usize
            } else if elements.len() <= 65536 {
                2
            } else {
                4
            };
            let idx = cur.decode_enum_index(byte_len, max_value)? as usize;
            let variant = elements
                .get(idx)
                .ok_or_else(|| DecodeError::new(format!("enum `{name}` index {idx} OOB")))?;
            Ok(RuntimeValue::String(variant.clone()))
        }
        TypeDescriptor::Cell { of } | TypeDescriptor::Alias { of, .. } => walk(of, cur),
        TypeDescriptor::Map { .. }
        | TypeDescriptor::Set { .. }
        | TypeDescriptor::List { .. }
        | TypeDescriptor::MerkleTree { .. }
        | TypeDescriptor::HistoricMerkleTree { .. }
        | TypeDescriptor::Contract { .. } => Err(DecodeError::new(format!(
            "descriptor `{}` is a storage shape, not an atom-shaped type — \
             call the matching walk_<shape> helper instead",
            descriptor_kind(d)
        ))),
    }
}

/// Walk a single [`AtomBuffer`] against `d`. Convenience for `Cell`-
/// or scalar-shaped ledger fields.
pub fn walk_cell(d: &TypeDescriptor, buf: &AtomBuffer) -> DecodeResult<RuntimeValue> {
    let mut cur = AtomCursor::new(&buf.atoms);
    let v = walk(d, &mut cur)?;
    cur.finish()?;
    Ok(v)
}

/// Walk a `Counter` ledger snapshot. Counter is always 8-byte unsigned.
pub fn walk_counter(buf: &AtomBuffer) -> DecodeResult<RuntimeValue> {
    let mut cur = AtomCursor::new(&buf.atoms);
    let n = cur.decode_uint_u128(8)?;
    cur.finish()?;
    Ok(RuntimeValue::Int(i128::try_from(n).map_err(|_| {
        DecodeError::new(format!("Counter value {n} exceeds i128 range"))
    })?))
}

/// Walk a `Map<K, V>` ledger snapshot. Keys are projected to strings
/// (hex for `Bytes<N>`/`Field`, decimal for `Uint<…>`/`Counter`,
/// variant name for `Enum`, JSON-stringified for nested shapes) so
/// the result is a [`RuntimeValue::Object`].
pub fn walk_map(
    key: &TypeDescriptor,
    value: &TypeDescriptor,
    entries: &[(AtomBuffer, AtomBuffer)],
) -> DecodeResult<RuntimeValue> {
    let mut obj = BTreeMap::new();
    for (k_buf, v_buf) in entries {
        let mut k_cur = AtomCursor::new(&k_buf.atoms);
        let k_val = walk(key, &mut k_cur)?;
        k_cur.finish()?;
        let mut v_cur = AtomCursor::new(&v_buf.atoms);
        let v_val = if v_buf.atoms.is_empty() {
            RuntimeValue::Null
        } else {
            let v = walk(value, &mut v_cur)?;
            v_cur.finish()?;
            v
        };
        obj.insert(stringify_key(&k_val), v_val);
    }
    Ok(RuntimeValue::Object(obj))
}

/// Walk a `Set<T>` ledger snapshot.
pub fn walk_set(d: &TypeDescriptor, entries: &[AtomBuffer]) -> DecodeResult<RuntimeValue> {
    let mut arr = Vec::with_capacity(entries.len());
    for buf in entries {
        let mut cur = AtomCursor::new(&buf.atoms);
        arr.push(walk(d, &mut cur)?);
        cur.finish()?;
    }
    Ok(RuntimeValue::Array(arr))
}

/// Walk a `List<T>` ledger snapshot.
pub fn walk_list(d: &TypeDescriptor, entries: &[AtomBuffer]) -> DecodeResult<RuntimeValue> {
    let mut arr = Vec::with_capacity(entries.len());
    for buf in entries {
        let mut cur = AtomCursor::new(&buf.atoms);
        arr.push(walk(d, &mut cur)?);
        cur.finish()?;
    }
    Ok(RuntimeValue::Array(arr))
}

/// Walk a `MerkleTree<depth, T>` snapshot into a
/// `{ root: Bytes, height: Int }` object.
pub fn walk_merkle_tree(snap: &MerkleTreeSnapshot) -> RuntimeValue {
    let mut obj = BTreeMap::new();
    obj.insert("root".to_owned(), RuntimeValue::Bytes(snap.root.clone()));
    obj.insert(
        "height".to_owned(),
        RuntimeValue::Int(i128::from(snap.height)),
    );
    RuntimeValue::Object(obj)
}

/// Walk a `HistoricMerkleTree<depth, T>` snapshot into a
/// `{ live: MerkleTree, history: [MerkleTree] }` object.
pub fn walk_historic_merkle_tree(snap: &HistoricMerkleTreeSnapshot) -> RuntimeValue {
    let mut obj = BTreeMap::new();
    obj.insert("live".to_owned(), walk_merkle_tree(&snap.live));
    obj.insert(
        "history".to_owned(),
        RuntimeValue::Array(snap.history.iter().map(walk_merkle_tree).collect()),
    );
    RuntimeValue::Object(obj)
}

fn descriptor_kind(d: &TypeDescriptor) -> &'static str {
    match d {
        TypeDescriptor::Boolean => "Boolean",
        TypeDescriptor::Counter => "Counter",
        TypeDescriptor::Field => "Field",
        TypeDescriptor::Uint { .. } => "Uint",
        TypeDescriptor::Bytes { .. } => "Bytes",
        TypeDescriptor::Opaque { .. } => "Opaque",
        TypeDescriptor::Vector { .. } => "Vector",
        TypeDescriptor::Tuple { .. } => "Tuple",
        TypeDescriptor::Struct { .. } => "Struct",
        TypeDescriptor::Enum { .. } => "Enum",
        TypeDescriptor::Cell { .. } => "Cell",
        TypeDescriptor::Alias { .. } => "Alias",
        TypeDescriptor::Map { .. } => "Map",
        TypeDescriptor::Set { .. } => "Set",
        TypeDescriptor::List { .. } => "List",
        TypeDescriptor::MerkleTree { .. } => "MerkleTree",
        TypeDescriptor::HistoricMerkleTree { .. } => "HistoricMerkleTree",
        TypeDescriptor::Contract { .. } => "Contract",
    }
}

/// Mirror compactc's `CompactTypeUnsignedInteger` byte-width
/// resolution: explicit `alignment_bytes` wins, otherwise it's the
/// smallest byte count covering `maxval`.
pub fn uint_byte_len(maxval: &IntLit, alignment_bytes: Option<&u32>) -> usize {
    if let Some(b) = alignment_bytes {
        return *b as usize;
    }
    let n = maxval.0;
    let zero = I256::from(0u8);
    if n == zero {
        return 1;
    }
    let mut bytes = 0usize;
    let mut cap = I256::from(1u8);
    while cap <= n {
        cap = cap.saturating_mul(I256::from(256u32));
        bytes += 1;
        if bytes >= 16 {
            return 16;
        }
    }
    bytes
}

fn stringify_key(v: &RuntimeValue) -> String {
    match v {
        RuntimeValue::Null => "null".to_owned(),
        RuntimeValue::Bool(b) => b.to_string(),
        RuntimeValue::Int(i) => i.to_string(),
        RuntimeValue::Bytes(b) => hex::encode(b),
        RuntimeValue::String(s) => s.clone(),
        RuntimeValue::Array(_) | RuntimeValue::Object(_) => {
            serde_json::to_string(&serde_json::Value::from(v.clone())).unwrap_or_default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_runtime_ir::ir::StructField;

    fn cur<'a>(atoms: &'a [Vec<u8>]) -> AtomCursor<'a> {
        AtomCursor::new(atoms)
    }

    fn buf(parts: &[&[u8]]) -> Vec<Vec<u8>> {
        parts.iter().map(|a| a.to_vec()).collect()
    }

    #[test]
    fn walks_boolean() {
        let atoms = buf(&[&[1u8]]);
        let mut c = cur(&atoms);
        assert_eq!(walk(&TypeDescriptor::Boolean, &mut c).unwrap(), RuntimeValue::Bool(true));
        c.finish().unwrap();
    }

    #[test]
    fn walks_counter() {
        let atoms = buf(&[&[42u8]]);
        let mut c = cur(&atoms);
        assert_eq!(walk(&TypeDescriptor::Counter, &mut c).unwrap(), RuntimeValue::Int(42));
        c.finish().unwrap();
    }

    #[test]
    fn walks_field_as_bytes() {
        let mut bytes = vec![0u8; 32];
        bytes[0] = 0xab;
        let atoms = buf(&[&bytes]);
        let mut c = cur(&atoms);
        let v = walk(&TypeDescriptor::Field, &mut c).unwrap();
        match v {
            RuntimeValue::Bytes(b) => assert_eq!(b.len(), 32),
            other => panic!("expected Bytes, got {other:?}"),
        }
    }

    #[test]
    fn walks_uint_with_alignment() {
        let atoms = buf(&[&[0xef, 0xbe]]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Uint {
            maxval: IntLit::from_u128(0xffff),
            alignment_bytes: Some(2),
        };
        assert_eq!(walk(&d, &mut c).unwrap(), RuntimeValue::Int(0xbeef));
    }

    #[test]
    fn walks_uint_inferred_byte_len() {
        let atoms = buf(&[&[0xff]]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Uint {
            maxval: IntLit::from_u128(255),
            alignment_bytes: None,
        };
        assert_eq!(walk(&d, &mut c).unwrap(), RuntimeValue::Int(255));
    }

    #[test]
    fn walks_bytes_zero_pads() {
        let atoms = buf(&[&[0x01, 0x02]]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Bytes { length: 4 };
        assert_eq!(
            walk(&d, &mut c).unwrap(),
            RuntimeValue::Bytes(vec![1, 2, 0, 0])
        );
    }

    #[test]
    fn walks_opaque_string() {
        let atoms = buf(&["hello".as_bytes()]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Opaque {
            ts_type: "string".into(),
        };
        assert_eq!(walk(&d, &mut c).unwrap(), RuntimeValue::String("hello".into()));
    }

    #[test]
    fn walks_opaque_uint8array() {
        let atoms = buf(&[&[1, 2, 3]]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Opaque {
            ts_type: "Uint8Array".into(),
        };
        assert_eq!(walk(&d, &mut c).unwrap(), RuntimeValue::Bytes(vec![1, 2, 3]));
    }

    #[test]
    fn walks_vector_of_bool() {
        let atoms = buf(&[&[], &[1u8], &[]]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Vector {
            length: 3,
            elt_type: Box::new(TypeDescriptor::Boolean),
        };
        assert_eq!(
            walk(&d, &mut c).unwrap(),
            RuntimeValue::Array(vec![
                RuntimeValue::Bool(false),
                RuntimeValue::Bool(true),
                RuntimeValue::Bool(false),
            ])
        );
    }

    #[test]
    fn walks_tuple() {
        let atoms = buf(&[&[1u8], &[5u8]]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Tuple {
            types: vec![TypeDescriptor::Boolean, TypeDescriptor::Counter],
        };
        assert_eq!(
            walk(&d, &mut c).unwrap(),
            RuntimeValue::Array(vec![RuntimeValue::Bool(true), RuntimeValue::Int(5)])
        );
    }

    #[test]
    fn walks_struct_with_named_fields() {
        let atoms = buf(&[&[1u8], &[7u8]]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Struct {
            name: "Foo".into(),
            elements: vec![
                StructField {
                    name: "active".into(),
                    field_type: TypeDescriptor::Boolean,
                },
                StructField {
                    name: "count".into(),
                    field_type: TypeDescriptor::Counter,
                },
            ],
        };
        let v = walk(&d, &mut c).unwrap();
        match v {
            RuntimeValue::Object(o) => {
                assert_eq!(o.get("active"), Some(&RuntimeValue::Bool(true)));
                assert_eq!(o.get("count"), Some(&RuntimeValue::Int(7)));
            }
            other => panic!("expected Object, got {other:?}"),
        }
    }

    #[test]
    fn walks_enum_to_variant_name() {
        let atoms = buf(&[&[1u8]]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Enum {
            name: "State".into(),
            elements: vec!["Idle".into(), "Active".into(), "Done".into()],
        };
        assert_eq!(walk(&d, &mut c).unwrap(), RuntimeValue::String("Active".into()));
    }

    #[test]
    fn walks_alias_passes_through() {
        let atoms = buf(&[&[1u8]]);
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Alias {
            name: "MyBool".into(),
            of: Box::new(TypeDescriptor::Boolean),
        };
        assert_eq!(walk(&d, &mut c).unwrap(), RuntimeValue::Bool(true));
    }

    #[test]
    fn storage_shape_errors_through_walk() {
        let atoms: Vec<Vec<u8>> = vec![];
        let mut c = cur(&atoms);
        let d = TypeDescriptor::Map {
            key: Box::new(TypeDescriptor::Counter),
            value: Box::new(TypeDescriptor::Boolean),
        };
        let err = walk(&d, &mut c).unwrap_err();
        assert!(format!("{err}").contains("storage shape"));
    }

    #[test]
    fn walk_cell_finishes_cursor() {
        let buf = AtomBuffer::new(vec![vec![1u8]]);
        assert_eq!(
            walk_cell(&TypeDescriptor::Boolean, &buf).unwrap(),
            RuntimeValue::Bool(true)
        );
    }

    #[test]
    fn walk_counter_helper() {
        let buf = AtomBuffer::new(vec![vec![10u8]]);
        assert_eq!(walk_counter(&buf).unwrap(), RuntimeValue::Int(10));
    }

    #[test]
    fn walk_map_stringifies_keys() {
        let entries = vec![
            (
                AtomBuffer::new(vec![vec![1u8]]),
                AtomBuffer::new(vec![vec![1u8]]),
            ),
            (
                AtomBuffer::new(vec![vec![2u8]]),
                AtomBuffer::new(vec![vec![]]),
            ),
        ];
        let v = walk_map(&TypeDescriptor::Counter, &TypeDescriptor::Boolean, &entries).unwrap();
        match v {
            RuntimeValue::Object(o) => {
                assert_eq!(o.get("1"), Some(&RuntimeValue::Bool(true)));
                assert_eq!(o.get("2"), Some(&RuntimeValue::Bool(false)));
            }
            other => panic!("expected Object, got {other:?}"),
        }
    }

    #[test]
    fn walk_set_emits_array() {
        let entries = vec![
            AtomBuffer::new(vec![vec![1u8]]),
            AtomBuffer::new(vec![vec![2u8]]),
        ];
        let v = walk_set(&TypeDescriptor::Counter, &entries).unwrap();
        assert_eq!(
            v,
            RuntimeValue::Array(vec![RuntimeValue::Int(1), RuntimeValue::Int(2)])
        );
    }

    #[test]
    fn walk_list_emits_array() {
        let entries = vec![
            AtomBuffer::new(vec![vec![10u8]]),
            AtomBuffer::new(vec![vec![20u8]]),
            AtomBuffer::new(vec![vec![30u8]]),
        ];
        let v = walk_list(&TypeDescriptor::Counter, &entries).unwrap();
        assert_eq!(
            v,
            RuntimeValue::Array(vec![
                RuntimeValue::Int(10),
                RuntimeValue::Int(20),
                RuntimeValue::Int(30),
            ])
        );
    }

    #[test]
    fn walk_merkle_tree_emits_root_height() {
        let snap = MerkleTreeSnapshot {
            root: vec![0xaa, 0xbb],
            height: 3,
        };
        let v = walk_merkle_tree(&snap);
        match v {
            RuntimeValue::Object(o) => {
                assert_eq!(o.get("root"), Some(&RuntimeValue::Bytes(vec![0xaa, 0xbb])));
                assert_eq!(o.get("height"), Some(&RuntimeValue::Int(3)));
            }
            other => panic!("expected Object, got {other:?}"),
        }
    }

    #[test]
    fn walk_historic_merkle_tree_includes_history() {
        let snap = HistoricMerkleTreeSnapshot {
            live: MerkleTreeSnapshot {
                root: vec![1],
                height: 1,
            },
            history: vec![MerkleTreeSnapshot {
                root: vec![2],
                height: 1,
            }],
        };
        let v = walk_historic_merkle_tree(&snap);
        match v {
            RuntimeValue::Object(o) => {
                assert!(matches!(o.get("live"), Some(RuntimeValue::Object(_))));
                assert!(matches!(o.get("history"), Some(RuntimeValue::Array(_))));
            }
            other => panic!("expected Object, got {other:?}"),
        }
    }

    #[test]
    fn uint_byte_len_alignment_wins() {
        let n = IntLit::from_u128(255);
        assert_eq!(uint_byte_len(&n, Some(&8)), 8);
        assert_eq!(uint_byte_len(&n, None), 1);
    }

    #[test]
    fn uint_byte_len_zero_is_one() {
        assert_eq!(uint_byte_len(&IntLit::ZERO, None), 1);
    }
}
