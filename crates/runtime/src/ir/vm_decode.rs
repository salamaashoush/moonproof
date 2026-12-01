//! Decode IR `vm-ops` JSON into ledger `Op<ResultModeGather, InMemoryDB>`.
//!
//! Each `vm-op` JSON object is one VM instruction the on-chain runtime
//! consumes (`push`, `idx`, `addi`, `ins`, ...). The IR emitter
//! pre-expands the recipe so consumers see concrete ops, but argument
//! values can still reference runtime-evaluated expressions via
//! `{"vm": "ref", "type": <descriptor>, "value": <expression>}`. The
//! decoder resolves those refs against the current scope before
//! constructing the typed `Op`.

use std::borrow::Cow;

use moonproof_ledger::base_crypto::fab::AlignedValue;
use moonproof_ledger::onchain_runtime::ops::{Key, Op};
use moonproof_ledger::onchain_runtime::result_mode::ResultModeGather;
use moonproof_ledger::onchain_runtime::state::{AlignedValueChecked, StateValue};
use moonproof_ledger::storage::arena::Sp;
use moonproof_ledger::storage::db::InMemoryDB;
use moonproof_ledger::storage::storage::Array as StorageArray;
use moonproof_runtime_ir::ir::{RuntimeIr, VmInstr};
use moonproof_runtime_ir::RuntimeValue as Value;
use rustc_hash::FxHashMap;

use super::descriptor::{
    encode_bool, encode_bytes, encode_default, encode_field, encode_literal, encode_uint,
    json_as_u128,
};
use super::error::{IrDriverError, Result};

/// Evaluation scope passed to the vm-op decoder so `vm: ref` refs can
/// resolve to concrete values.
pub struct EvalScope<'a> {
    /// IR root — for descriptor lookups (used by future expansions
    /// that resolve runtime-typed paths).
    #[allow(dead_code)]
    pub ir: &'a RuntimeIr,
    /// Local variable bindings from `Statement::Const`.
    pub locals: &'a FxHashMap<String, Value>,
    /// Circuit arguments from the caller. Looked up by `resolve_expr`
    /// when a `Var` reference matches an argument name.
    pub args: &'a FxHashMap<String, Value>,
}

impl EvalScope<'_> {
    /// Fast-path resolver for an expression stored as a `RuntimeValue`
    /// inside a VM-op `{vm: "ref", value: ...}` slot. Handles the
    /// overwhelming common case (`{"kind": "var", "name": "..."}`) with
    /// zero allocations and zero `serde` deserialization, borrowing
    /// directly from `args` / `locals`.
    fn resolve_ref_value<'s>(&'s self, inner: &'s Value) -> Result<Cow<'s, Value>> {
        if let Some(obj) = inner.as_object() {
            match obj.get("kind").and_then(Value::as_str) {
                Some("var") => {
                    if let Some(name) = obj.get("name").and_then(Value::as_str) {
                        if let Some(v) = self.args.get(name) {
                            return Ok(Cow::Borrowed(v));
                        }
                        return self
                            .locals
                            .get(name)
                            .map(Cow::Borrowed)
                            .ok_or_else(|| IrDriverError::UnboundVariable(name.to_owned()));
                    }
                }
                Some("literal") => {
                    if let Some(v) = obj.get("value") {
                        return Ok(Cow::Borrowed(v));
                    }
                }
                _ => {}
            }
        }
        let expr: moonproof_runtime_ir::ir::Expression = crate::ir::interp::decode_value_as(inner)
            .map_err(|e| IrDriverError::InvalidIr(format!("ref.value not an Expression: {e}")))?;
        self.resolve_expr(&expr).map(Cow::Owned)
    }
    /// Resolve an expression IR node against the current scope to a
    /// JSON value. Used by VM-op decoding to turn `{vm: ref, value:
    /// <expr>}` runtime-typed values into JSON for re-encoding via
    /// the descriptor. The scope here is read-only — only pure
    /// expressions (`Var`, `Literal`, `EnumRef`, `Default`) are
    /// supported. Side-effecting expressions (`Call`, `AdtOp`)
    /// don't reach this decoder; they live in the `arguments` slot
    /// of an `AdtOpInvocation`, where they're evaluated by the
    /// interpreter before the vm-op is decoded.
    pub fn resolve_expr(&self, expr: &moonproof_runtime_ir::ir::Expression) -> Result<Value> {
        use moonproof_runtime_ir::ir::Expression as E;
        use moonproof_runtime_ir::ir::TypeDescriptor as T;
        match expr {
            E::Var { name } => {
                if let Some(v) = self.args.get(name) {
                    return Ok(v.clone());
                }
                self.locals
                    .get(name)
                    .cloned()
                    .ok_or_else(|| IrDriverError::UnboundVariable(name.clone()))
            }
            E::Literal { value } => Ok(value.clone()),
            E::EnumRef { of_type, variant } => match of_type {
                T::Enum { elements, name } => {
                    if !elements.iter().any(|v| v == variant) {
                        return Err(IrDriverError::TypeMismatch(format!(
                            "enum {name} has no variant '{variant}' (variants: {elements:?})"
                        )));
                    }
                    Ok(Value::String(variant.clone()))
                }
                other => Err(IrDriverError::TypeMismatch(format!(
                    "enum-ref descriptor not an Enum: {other:?}"
                ))),
            },
            // `(default type)` — returns the wire-format zero of the
            // descriptor as JSON. We materialize it by encoding the
            // default AlignedValue and decoding it back through the
            // same descriptor, so the JSON shape matches what
            // `encode_literal` would produce for an explicit zero.
            // Used by stdlib helpers like `default<Bytes<32>>` and
            // `default<Field>` (e.g. `tiny.compact`'s `clear` circuit
            // that resets the authority field to its default).
            E::Default { of_type } => {
                let av = super::descriptor::encode_default(of_type)?;
                super::descriptor::decode_aligned_value_full(of_type, &av)
            }
            // `emit(ShieldedSpend { nullifier: n })` lowers to vm-ops
            // whose refs project fields out of the event value.
            E::New { of_type, arguments } => {
                let values = arguments
                    .iter()
                    .map(|a| self.resolve_expr(a))
                    .collect::<Result<Vec<_>>>()?;
                super::interp::construct(of_type, values)
            }
            E::EltRef { value, field, .. } => {
                let v = self.resolve_expr(value)?;
                v.as_object()
                    .and_then(|obj| obj.get(field).cloned())
                    .ok_or_else(|| {
                        IrDriverError::TypeMismatch(format!("field '{field}' not in struct {v}"))
                    })
            }
            other => Err(IrDriverError::unimplemented(format!(
                "expression in vm-op ref position: {other:?}"
            ))),
        }
    }
}

/// Decode one vm-instr into a typed `Op<ResultModeGather, InMemoryDB>`.
pub fn decode_op(
    instr: &VmInstr,
    scope: &EvalScope<'_>,
) -> Result<Op<ResultModeGather, InMemoryDB>> {
    let op_name = instr
        .op()
        .ok_or_else(|| IrDriverError::InvalidIr("vm-op missing 'op' key".into()))?;
    match op_name {
        "push" => {
            let storage = instr_field_bool(instr, "storage")?;
            let value = instr_field(instr, "value")?;
            let state_value = checked_state_value(&decode_state_value(value, scope)?)?;
            Ok(Op::Push {
                storage,
                value: state_value,
            })
        }
        "idx" => {
            let cached = instr_field_bool(instr, "cached")?;
            let push_path = instr_field_bool(instr, "pushPath")?;
            let path = instr_field(instr, "path")?;
            let path_keys = decode_path(path, scope)?;
            Ok(Op::Idx {
                cached,
                push_path,
                path: StorageArray::from(path_keys),
            })
        }
        "ins" => {
            let cached = instr_field_bool(instr, "cached")?;
            let n = instr_int(instr, "ins", "n", scope)?;
            Ok(Op::Ins { cached, n })
        }
        "addi" => Ok(Op::Addi {
            immediate: instr_int(instr, "addi", "immediate", scope)?,
        }),
        "subi" => Ok(Op::Subi {
            immediate: instr_int(instr, "subi", "immediate", scope)?,
        }),
        "popeq" => {
            let cached = instr_field_bool(instr, "cached")?;
            // The result-descriptor field tells consumers what type
            // the popeq read produces; the `result` payload itself is
            // computed from the gathered read at execution time.
            // For ResultModeGather the result slot is `()`.
            Ok(Op::Popeq { cached, result: () })
        }
        "noop" => {
            let n_raw =
                decode_int_arg(instr_field(instr, "n").unwrap_or(&Value::Null), scope).unwrap_or(0);
            let n_u32 = u32::try_from(n_raw).unwrap_or(0);
            Ok(Op::Noop { n: n_u32 })
        }
        "pop" => Ok(Op::Pop),
        "lt" => Ok(Op::Lt),
        "eq" => Ok(Op::Eq),
        "neg" => Ok(Op::Neg),
        "size" => Ok(Op::Size),
        "member" => Ok(Op::Member),
        "rem" => {
            let cached = instr_field_bool(instr, "cached")?;
            Ok(Op::Rem { cached })
        }
        "dup" => Ok(Op::Dup {
            n: instr_int(instr, "dup", "n", scope)?,
        }),
        "swap" => Ok(Op::Swap {
            n: instr_int(instr, "swap", "n", scope)?,
        }),
        "concat" => {
            let cached = instr_field_bool(instr, "cached")?;
            let n = instr_int(instr, "concat", "n", scope)?;
            Ok(Op::Concat { cached, n })
        }
        "ckpt" => Ok(Op::Ckpt),
        // Untyped numeric add (`Op::Add` at `onchain-vm/src/ops.rs:150`):
        // pops two stack-tops and pushes their sum. Used by
        // `mintShieldedToken`'s "increment existing entry in
        // shielded_mints" path.
        "add" => Ok(Op::Add),
        "sub" => Ok(Op::Sub),
        // `Op::Branch{skip}` — conditional skip when the top-of-stack
        // is a `Cell(false)` value (`onchain-vm/src/ops.rs:136`). Used
        // by mint's `if member` short-circuit, and any contract
        // emitting an `if`-with-state inside a kernel call.
        "branch" => Ok(Op::Branch {
            skip: instr_int(instr, "branch", "skip", scope)?,
        }),
        "jmp" => Ok(Op::Jmp {
            skip: instr_int(instr, "jmp", "skip", scope)?,
        }),
        "and" => Ok(Op::And),
        "or" => Ok(Op::Or),
        "new" => Ok(Op::New),
        "type" => Ok(Op::Type),
        "log" => Ok(Op::Log),
        "root" => Ok(Op::Root),
        other => Err(IrDriverError::unimplemented(format!(
            "vm op '{other}' not yet handled by the IR driver"
        ))),
    }
}

fn instr_field<'a>(instr: &'a VmInstr, key: &str) -> Result<&'a Value> {
    instr
        .0
        .get(key)
        .ok_or_else(|| IrDriverError::InvalidIr(format!("vm-op missing field '{key}'")))
}

/// Integer field `key` of vm-op `op`, narrowed to the width `Op` stores.
fn instr_int<T: TryFrom<u128>>(
    instr: &VmInstr,
    op: &str,
    key: &str,
    scope: &EvalScope<'_>,
) -> Result<T> {
    let n = decode_int_arg(instr_field(instr, key)?, scope)?;
    T::try_from(n).map_err(|_| {
        IrDriverError::TypeMismatch(format!(
            "{op}.{key} out of {}: {n}",
            std::any::type_name::<T>()
        ))
    })
}

fn instr_field_bool(instr: &VmInstr, key: &str) -> Result<bool> {
    instr
        .0
        .get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| IrDriverError::InvalidIr(format!("vm-op field '{key}' not a bool")))
}

/// Decode a value that should resolve to an integer. Handles raw JSON
/// numbers, `{vm: align, value, bytes}` literal-aligned values, and
/// `{vm: value->int, value: <ref-or-align>}` runtime helpers.
pub fn decode_int_arg(value: &Value, scope: &EvalScope<'_>) -> Result<u128> {
    if value.is_number() || value.is_string() {
        return json_as_u128(value);
    }
    let obj = value
        .as_object()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("expected object int arg, got {value}")))?;
    if let Some(vm_kind) = obj.get("vm").and_then(Value::as_str) {
        match vm_kind {
            "align" => {
                let v = obj
                    .get("value")
                    .ok_or_else(|| IrDriverError::InvalidIr("align missing 'value'".into()))?;
                json_as_u128(v)
            }
            "value->int" => {
                let inner = obj
                    .get("value")
                    .ok_or_else(|| IrDriverError::InvalidIr("value->int missing 'value'".into()))?;
                decode_int_arg(inner, scope)
            }
            "ref" => {
                let inner = obj
                    .get("value")
                    .ok_or_else(|| IrDriverError::InvalidIr("ref missing 'value'".into()))?;
                let resolved = scope.resolve_ref_value(inner)?;
                json_as_u128(&resolved)
            }
            // `{vm: add, left: <int-arg>, right: <int-arg>}` — pure
            // numeric addition at the VM-record level. Compactc
            // emits this when the standard library wraps an
            // expression like `(+ 2 (rt-max-sizeof T))` for
            // `concat.n`.
            "add" => {
                let left = obj
                    .get("left")
                    .ok_or_else(|| IrDriverError::InvalidIr("vm:add missing 'left'".into()))?;
                let right = obj
                    .get("right")
                    .ok_or_else(|| IrDriverError::InvalidIr("vm:add missing 'right'".into()))?;
                let l = decode_int_arg(left, scope)?;
                let r = decode_int_arg(right, scope)?;
                l.checked_add(r).ok_or_else(|| {
                    IrDriverError::TypeMismatch(format!("vm:add overflow: {l} + {r} exceeds u128"))
                })
            }
            // `{vm: max-sizeof, type: T}` — produces the maximum
            // encoded byte size for any value of type `T`. Mirrors
            // the canonical Rust impl `<T>::alignment().max_aligned_size()`
            // surfaced via [`AlignmentExt`]. Compactc emits this in
            // the `n` slot of `concat` ops inside `List.head`'s
            // recipe (and any future stdlib helper wrapping a
            // value of dynamic type in a single fixed-size slot).
            "max-sizeof" => {
                use moonproof_ledger::transient_crypto::fab::AlignmentExt;
                let type_obj = obj.get("type").ok_or_else(|| {
                    IrDriverError::InvalidIr("vm:max-sizeof missing 'type'".into())
                })?;
                let descriptor: moonproof_runtime_ir::ir::TypeDescriptor =
                    crate::ir::interp::decode_value_as(type_obj).map_err(|e| {
                        IrDriverError::InvalidIr(format!(
                            "vm:max-sizeof.type not a TypeDescriptor: {e}"
                        ))
                    })?;
                // Encode the descriptor's default value to materialize
                // its concrete `Alignment`, then take `max_aligned_size()`.
                // The concrete value's bytes don't matter — only the
                // alignment shape is consulted.
                let av = encode_default(&descriptor)?;
                Ok(av.alignment.max_aligned_size() as u128)
            }
            other => Err(IrDriverError::unimplemented(format!(
                "vm wrapper '{other}' in int arg position"
            ))),
        }
    } else {
        Err(IrDriverError::InvalidIr(format!(
            "object int arg has no 'vm' key: {value}"
        )))
    }
}

/// Decode a path JSON array (each element is an `align` literal or a
/// `ref` expression) into a list of `Key` entries.
fn decode_path(value: &Value, scope: &EvalScope<'_>) -> Result<Vec<Key>> {
    let arr = value
        .as_array()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("path not an array: {value}")))?;
    let mut out = Vec::with_capacity(arr.len());
    for elt in arr {
        out.push(decode_path_elt(elt, scope)?);
    }
    Ok(out)
}

/// Fast-path encoder for `{vm: "ref", type: <descriptor>, value: ...}`
/// avoiding `serde` `TypeDescriptor` deserialization for primitive leaf
/// types (`bytes`, `boolean`, `field`, `uint`).
fn encode_ref_with_type_value(type_obj: &Value, resolved: &Value) -> Result<AlignedValue> {
    if let Some(obj) = type_obj.as_object() {
        match obj.get("kind").and_then(Value::as_str) {
            Some("bytes") => {
                if let Some(len) = obj.get("length").and_then(Value::as_u64) {
                    if let Ok(len32) = u32::try_from(len) {
                        return encode_bytes(len32, resolved);
                    }
                }
            }
            Some("boolean") => return encode_bool(resolved),
            Some("field") => return encode_field(resolved),
            Some("uint") => {
                if let Some(max_v) = obj.get("maxval") {
                    if let Ok(max_u128) = json_as_u128(max_v) {
                        let max_lit = moonproof_runtime_ir::ir::IntLit::from_u128(max_u128);
                        return encode_uint(&max_lit, resolved);
                    }
                }
            }
            _ => {}
        }
    }
    let descriptor: moonproof_runtime_ir::ir::TypeDescriptor =
        crate::ir::interp::decode_value_as(type_obj)
            .map_err(|e| IrDriverError::InvalidIr(format!("ref.type not a TypeDescriptor: {e}")))?;
    encode_literal(&descriptor, resolved)
}

fn decode_path_elt(value: &Value, scope: &EvalScope<'_>) -> Result<Key> {
    // The IR's `vmop->json` line 273 emits VMstack as the bare string
    // `"@stack"`, not a wrapped object. Match that shape directly.
    if value.as_str() == Some("@stack") {
        return Ok(Key::Stack);
    }
    let obj = value
        .as_object()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("path elt not an object: {value}")))?;
    if let Some(vm_kind) = obj.get("vm").and_then(Value::as_str) {
        match vm_kind {
            "align" => {
                let v = obj
                    .get("value")
                    .ok_or_else(|| IrDriverError::InvalidIr("align missing 'value'".into()))?;
                let bytes = obj.get("bytes").and_then(Value::as_u64).unwrap_or(1);
                let n = json_as_u128(v)?;
                let av = align_value_with_bytes(n, bytes)?;
                Ok(Key::Value(checked_key(av)?))
            }
            "stack" => Ok(Key::Stack),
            "ref" => {
                let inner = obj
                    .get("value")
                    .ok_or_else(|| IrDriverError::InvalidIr("path ref missing 'value'".into()))?;
                let resolved = scope.resolve_ref_value(inner)?;
                // For runtime-computed paths we encode the resolved JSON
                // through the reference type descriptor if present.
                if let Some(type_obj) = obj.get("type") {
                    let av = encode_ref_with_type_value(type_obj, &resolved)?;
                    Ok(Key::Value(checked_key(av)?))
                } else {
                    let n = json_as_u128(&resolved)?;
                    Ok(Key::Value(checked_key(align_value_with_bytes(n, 1)?)?))
                }
            }
            other => Err(IrDriverError::unimplemented(format!(
                "path elt vm wrapper '{other}'"
            ))),
        }
    } else {
        Err(IrDriverError::InvalidIr(format!(
            "path elt has no 'vm' key: {value}"
        )))
    }
}

/// Decode a `vm: state-value` object into a ledger `StateValue`.
pub fn decode_state_value(value: &Value, scope: &EvalScope<'_>) -> Result<StateValue<InMemoryDB>> {
    let obj = value
        .as_object()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("state-value not an object: {value}")))?;
    if obj.get("vm").and_then(Value::as_str) != Some("state-value") {
        return Err(IrDriverError::InvalidIr(format!(
            "expected vm=state-value, got {value}"
        )));
    }
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| IrDriverError::InvalidIr("state-value missing 'kind'".into()))?;
    match kind {
        "null" => Ok(StateValue::Null),
        "cell" | "adt" => {
            // `cell` and `adt` both produce a `StateValue::Cell`
            // holding a typed AlignedValue. The Compact emitter
            // prefers `adt` when the cell is wrapping a typed value
            // produced via a runtime-evaluated ref (e.g. Map.insert
            // pushes an `adt` state-value carrying the typed value).
            // The semantics are identical: a single AlignedValue
            // wrapped in a Cell.
            let inner = obj.get("value").ok_or_else(|| {
                IrDriverError::InvalidIr(format!("state-value {kind} missing 'value'"))
            })?;
            let av = decode_aligned_value(inner, scope)?;
            Ok(StateValue::Cell(Sp::new(av)))
        }
        "map" => {
            // `Map.resetToDefault` and `Set.resetToDefault` both
            // emit `{vm: state-value, kind: map, entries: [...]}`.
            // The runtime represents both as `StateValue::Map` with
            // an `AlignedValue → StateValue` table; an empty map is
            // the reset state. Non-empty entries are not produced by
            // any init-op we've seen — only by user-side
            // operations (`Map.insert`) — so they'd surface here
            // only if a contract pre-populated a map at construction
            // time, which the IR shapes today don't.
            let entries = obj.get("entries").and_then(Value::as_array);
            if let Some(entries) = entries {
                if !entries.is_empty() {
                    return Err(IrDriverError::unimplemented(
                        "state-value map with non-empty entries (no contract shape uses this yet)",
                    ));
                }
            }
            Ok(StateValue::Map(
                moonproof_ledger::storage::storage::HashMap::new(),
            ))
        }
        "array" => {
            // `state-value: array` carries a list of nested
            // state-values to construct an `Array(Vec<StateValue>)`.
            // identity_registry's `MerkleTree.resetToDefault` emits
            // an Array of `[merkle-tree, cell(u64(0))]` (the tree
            // pairs with a Counter for the next-leaf index).
            let values = obj.get("values").and_then(Value::as_array).ok_or_else(|| {
                IrDriverError::InvalidIr("state-value array missing 'values'".into())
            })?;
            let inner: Result<Vec<StateValue<InMemoryDB>>> = values
                .iter()
                .map(|v| decode_state_value(v, scope))
                .collect();
            Ok(StateValue::Array(StorageArray::from(inner?)))
        }
        "merkle-tree" => {
            // `MerkleTree.resetToDefault` emits a blank merkle tree
            // of declared depth. Non-empty entries would only show
            // up if a contract pre-populated the tree at construction
            // time (none of the committed test fixtures do this today).
            let depth_v = obj
                .get("depth")
                .ok_or_else(|| IrDriverError::InvalidIr("merkle-tree missing 'depth'".into()))?;
            let depth_u128 = json_as_u128(depth_v)?;
            let depth = u8::try_from(depth_u128).map_err(|_| {
                IrDriverError::TypeMismatch(format!(
                    "merkle-tree depth out of u8 range: {depth_u128}"
                ))
            })?;
            let entries = obj.get("entries").and_then(Value::as_array);
            if let Some(entries) = entries {
                if !entries.is_empty() {
                    return Err(IrDriverError::unimplemented(
                        "state-value merkle-tree with pre-populated entries",
                    ));
                }
            }
            Ok(StateValue::BoundedMerkleTree(
                moonproof_ledger::transient_crypto::merkle_tree::MerkleTree::<(), InMemoryDB>::blank(depth),
            ))
        }
        other => Err(IrDriverError::unimplemented(format!(
            "state-value kind '{other}'"
        ))),
    }
}

/// Decode an aligned-value description (typically `{vm: align, value,
/// bytes}` for literals or `{vm: ref, ...}` for runtime-computed
/// values).
fn decode_aligned_value(value: &Value, scope: &EvalScope<'_>) -> Result<AlignedValue> {
    let obj = value
        .as_object()
        .ok_or_else(|| IrDriverError::InvalidIr(format!("aligned-value not an object: {value}")))?;
    let kind = obj
        .get("vm")
        .and_then(Value::as_str)
        .ok_or_else(|| IrDriverError::InvalidIr("aligned-value missing 'vm'".into()))?;
    match kind {
        "align" => {
            let v = obj
                .get("value")
                .ok_or_else(|| IrDriverError::InvalidIr("align missing 'value'".into()))?;
            let bytes = obj.get("bytes").and_then(Value::as_u64).unwrap_or(1);
            let n = json_as_u128(v)?;
            align_value_with_bytes(n, bytes)
        }
        "ref" => {
            let type_obj = obj.get("type").ok_or_else(|| {
                IrDriverError::InvalidIr("aligned-value ref missing 'type'".into())
            })?;
            let inner = obj.get("value").ok_or_else(|| {
                IrDriverError::InvalidIr("aligned-value ref missing 'value'".into())
            })?;
            let resolved = scope.resolve_ref_value(inner)?;
            encode_ref_with_type_value(type_obj, &resolved)
        }
        "null" => {
            // `{vm: null, type: <descriptor>}` is the IR's
            // "wire-format zero of T" pushdown, used by every
            // `Cell.resetToDefault` init-op. The encoded bytes match
            // what the JS emitter produces via `_descriptor_N.alignment().toBytes(default)`.
            let type_obj = obj.get("type").ok_or_else(|| {
                IrDriverError::InvalidIr("aligned-value null missing 'type'".into())
            })?;
            let descriptor: moonproof_runtime_ir::ir::TypeDescriptor =
                crate::ir::interp::decode_value_as(type_obj).map_err(|e| {
                    IrDriverError::InvalidIr(format!("null.type not a TypeDescriptor: {e}"))
                })?;
            encode_default(&descriptor)
        }
        "aligned-concat" => {
            // `{vm: aligned-concat, values: [<aligned-value>...]}` —
            // recursively decode each inner aligned-value and
            // concatenate via `AlignedValue::concat`. Mirrors the
            // `VMaligned-concat` emit in `runtime-ir-passes.ss:288`,
            // used when a kernel ADT-op constructs a multi-atom
            // AlignedValue from individual fields.
            let values = obj.get("values").and_then(Value::as_array).ok_or_else(|| {
                IrDriverError::InvalidIr("aligned-concat missing 'values' array".into())
            })?;
            let avs: Result<Vec<AlignedValue>> = values
                .iter()
                .map(|v| decode_aligned_value(v, scope))
                .collect();
            let avs = avs?;
            Ok(AlignedValue::concat(avs.iter()))
        }
        "coin-commit" => {
            // `{vm: coin-commit, coin: <aligned-value>, recipient: <aligned-value>}`
            // — produces the 32-byte coin commitment.
            //
            // Mirrors `onchain-runtime-wasm/src/primitives.rs:135`'s
            // `runtimeCoinCommitment(coin, recipient)`:
            //   1. Convert the coin AlignedValue → typed `CoinInfo`
            //      (nonce + type_ + value).
            //   2. Convert the recipient AlignedValue → typed
            //      `Recipient::User(...)` or `Recipient::Contract(...)`
            //      (the Either's active branch — the inactive branch's
            //      bytes are NOT included in the commitment).
            //   3. Call `CoinInfo::commitment(&recipient)` which writes
            //      `b"midnight:zswap-cc[v1]" + coin.binary_repr() +
            //      (is_user, addr.0).binary_repr()` and SHA-256s it.
            //
            // The earlier raw-`binary_repr`-of-aligned-value approach
            // was wrong: an Either AlignedValue includes both branches'
            // bytes (1+32+32=65), but the canonical commitment only
            // includes the active branch (1+32=33). Going via the
            // typed `Recipient::try_from` conversion gets it right.
            let coin_inner = obj
                .get("coin")
                .ok_or_else(|| IrDriverError::InvalidIr("coin-commit missing 'coin'".into()))?;
            let recipient_inner = obj.get("recipient").ok_or_else(|| {
                IrDriverError::InvalidIr("coin-commit missing 'recipient'".into())
            })?;
            let coin_av = decode_aligned_value(coin_inner, scope)?;
            let recipient_av = decode_aligned_value(recipient_inner, scope)?;
            let coin: moonproof_ledger::coin_structure::coin::Info =
                moonproof_ledger::coin_structure::coin::Info::try_from(&**AsRef::<
                    moonproof_ledger::base_crypto::fab::Value,
                >::as_ref(
                    &coin_av
                ))
                .map_err(|e| {
                    IrDriverError::TypeMismatch(format!("coin-commit coin → CoinInfo: {e:?}"))
                })?;
            let recipient: moonproof_ledger::coin_structure::transfer::Recipient =
                moonproof_ledger::coin_structure::transfer::Recipient::try_from(&**AsRef::<
                    moonproof_ledger::base_crypto::fab::Value,
                >::as_ref(
                    &recipient_av
                ))
                .map_err(|e| {
                    IrDriverError::TypeMismatch(format!("coin-commit recipient → Recipient: {e:?}"))
                })?;
            Ok(AlignedValue::from(coin.commitment(&recipient)))
        }
        "leaf-hash" => {
            // `{vm: leaf-hash, value: <inner aligned-value>}` —
            // produces the 32-byte tree-leaf hash for the inner
            // value. Mirrors `transient_crypto::merkle_tree::leaf_hash`
            // (domain-separated SHA-256 over the value's binary repr).
            let inner = obj
                .get("value")
                .ok_or_else(|| IrDriverError::InvalidIr("leaf-hash missing 'value'".into()))?;
            let inner_av = decode_aligned_value(inner, scope)?;
            let hash = moonproof_ledger::transient_crypto::merkle_tree::leaf_hash(
                &moonproof_ledger::transient_crypto::fab::ValueReprAlignedValue(inner_av),
            );
            let moonproof_ledger::base_crypto::hash::HashOutput(bytes) = hash;
            Ok(AlignedValue::from(bytes))
        }
        other => Err(IrDriverError::unimplemented(format!(
            "aligned-value vm wrapper '{other}'"
        ))),
    }
}

/// The VM only pushes canonical values: every field atom below the
/// field modulus and every Merkle tree blank. A freshly decoded value
/// shares no children, so the tree walk in `try_into_checked` stays
/// linear in its size.
pub(crate) fn checked_state_value(
    value: &StateValue<InMemoryDB>,
) -> Result<StateValue<InMemoryDB, AlignedValueChecked>> {
    value.try_into_checked().map_err(|()| {
        IrDriverError::InvalidIr(
            "push value is not canonical: a field atom is not below the field modulus, \
             or a Merkle tree is not blank"
                .into(),
        )
    })
}

/// The VM only indexes by canonical values, so a key whose field atom
/// would alias another key through modular reduction is refused here.
pub(crate) fn checked_key(av: AlignedValue) -> Result<AlignedValueChecked> {
    AlignedValueChecked::try_from(av).map_err(|()| {
        IrDriverError::InvalidIr(
            "path key has a field atom that is not below the field modulus".into(),
        )
    })
}

/// Build an `AlignedValue` from a u128 with a specific byte width.
fn align_value_with_bytes(value: u128, bytes: u64) -> Result<AlignedValue> {
    let too_wide = |_| {
        IrDriverError::TypeMismatch(format!("align value {value} does not fit in {bytes} bytes"))
    };
    match bytes {
        1 => Ok(AlignedValue::from(u8::try_from(value).map_err(too_wide)?)),
        2 => Ok(AlignedValue::from(u16::try_from(value).map_err(too_wide)?)),
        4 => Ok(AlignedValue::from(u32::try_from(value).map_err(too_wide)?)),
        8 => Ok(AlignedValue::from(u64::try_from(value).map_err(too_wide)?)),
        16 => Ok(AlignedValue::from(value)),
        other => Err(IrDriverError::unimplemented(format!(
            "align width {other} bytes"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moonproof_ledger::base_crypto::fab::{
        Alignment, AlignmentAtom, Value as FabValue, ValueAtom,
    };

    /// A `Field` atom of 32 `0xff` bytes, far above the field modulus,
    /// so it aliases a smaller value under modular reduction.
    fn oversized_field() -> AlignedValue {
        AlignedValue::new(
            FabValue(vec![ValueAtom(vec![0xff; 32])]),
            Alignment::singleton(AlignmentAtom::Field),
        )
        .expect("32 bytes fit a field atom's alignment")
    }

    #[test]
    fn checked_key_accepts_a_canonical_value() {
        assert!(checked_key(AlignedValue::from(7u8)).is_ok());
    }

    #[test]
    fn checked_key_refuses_a_field_atom_above_the_modulus() {
        assert!(matches!(
            checked_key(oversized_field()),
            Err(IrDriverError::InvalidIr(_))
        ));
    }

    #[test]
    fn checked_state_value_accepts_a_canonical_cell() {
        let cell = StateValue::Cell(Sp::new(AlignedValue::from(7u8)));
        assert!(checked_state_value(&cell).is_ok());
    }

    #[test]
    fn checked_state_value_refuses_a_non_canonical_cell() {
        let cell = StateValue::Cell(Sp::new(oversized_field()));
        assert!(matches!(
            checked_state_value(&cell),
            Err(IrDriverError::InvalidIr(_))
        ));
    }
}
