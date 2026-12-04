//! Lift a `queryLedgerState(context, partialProofData, [ …ops… ])`
//! op-array into the IR's `vm-ops`.
//!
//! The two emit shapes differ only in encoding, not content. The JS
//! object's single key becomes the `op` value, `undefined` becomes
//! `null`, and the structural sub-shapes lower like so:
//!
//! ```text
//! { value: D.toValue(<bigint literal>), alignment: D.alignment() }
//!     ⇒  { vm: "align", bytes: <D scalar align>, value: <literal> }   // navigation index
//! { value: D.toValue(<expr>),           alignment: D.alignment() }
//!     ⇒  { vm: "ref", type: <D as value>, value: <expr> }             // key / payload
//! __compactRuntime.StateValue.newCell(inner).encode()
//!     ⇒  { vm: "state-value", kind: "cell", value: <inner> }
//! __compactRuntime.StateValue.newNull().encode()
//!     ⇒  { vm: "state-value", kind: "null" }
//! __compactRuntime.leafHash(inner)
//!     ⇒  { vm: "leaf-hash", value: <inner> }
//! __compactRuntime.alignedConcat(a, b, …)
//!     ⇒  { vm: "aligned-concat", values: [<a>, <b>, …] }
//! ```
//!
//! Align vs ref turns on the `toValue` argument: a compile-time bigint
//! literal is a state-tree navigation index (`align`); anything else is
//! a runtime key/payload value (`ref`), carrying its descriptor type and
//! the value as an IR expression — even a bool/string literal.

use std::collections::BTreeMap;

use moonproof_ir::ir::{FieldType, TypeDescriptor};
use moonproof_ir::{RuntimeValue, VmInstr};
use oxc_ast::ast::{
    Argument, ArrayExpression, ArrayExpressionElement, BinaryOperator, Expression,
    ObjectExpression, ObjectPropertyKind,
};

use crate::ast_util as ast;
use crate::descriptors::Descriptors;
use crate::error::{LiftError, Result};
use crate::lift_ctx::LiftCtx;
use crate::value_encode::descriptor_to_value;

/// Lift the op-array literal passed to `queryLedgerState`.
pub fn lift_op_array(
    arr: &ArrayExpression<'_>,
    desc: &Descriptors,
    reset: bool,
) -> Result<Vec<VmInstr>> {
    lift_op_array_with_ctx(arr, desc, None, reset)
}

/// Lift the op-array literal with an optional full [`LiftCtx`] so non-trivial
/// expressions embedded inside `toValue(...)` (e.g. MIP-0002 event payloads)
/// lift using the circuit expression lifter.
pub fn lift_op_array_with_ctx(
    arr: &ArrayExpression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<Vec<VmInstr>> {
    arr.elements
        .iter()
        .map(|el| lift_op(el, desc, ctx, reset))
        .collect()
}

fn lift_op(
    el: &ArrayExpressionElement<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<VmInstr> {
    match el {
        ArrayExpressionElement::ObjectExpression(o) => lift_op_object(o, desc, ctx, reset),
        // bare `'member'` / `'root'` / `'size'` / `'eq'` / `'log'` etc.
        ArrayExpressionElement::StringLiteral(s) => {
            let name = s
                .value
                .as_str()
                .ok_or_else(|| LiftError::lone_surrogate("vm-op"))?;
            Ok(single_op(name.to_owned()))
        }
        other => Err(LiftError::shape(
            "vm-op",
            format!("op-array element is not an object/string literal: {other:?}"),
        )),
    }
}

fn single_op(name: String) -> VmInstr {
    let mut map = BTreeMap::new();
    map.insert("op".to_owned(), RuntimeValue::String(name));
    VmInstr(map)
}

fn lift_op_object(
    o: &ObjectExpression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<VmInstr> {
    let mut props = o.properties.iter().filter_map(|p| match p {
        ObjectPropertyKind::ObjectProperty(op) => Some(op),
        ObjectPropertyKind::SpreadProperty(_) => None,
    });
    let op = props
        .next()
        .ok_or_else(|| LiftError::shape("vm-op", "empty op object"))?;
    if props.next().is_some() {
        return Err(LiftError::shape("vm-op", "op object has more than one key"));
    }
    let op_name =
        ast::key_name(&op.key).ok_or_else(|| LiftError::shape("vm-op", "computed op key"))?;

    let mut map = BTreeMap::new();
    map.insert("op".to_owned(), RuntimeValue::String(op_name.to_owned()));

    // Op args object (`{ n: 0 }`, `{ cached, pushPath, path }`, …).
    let args = ast::as_object(&op.value).ok_or_else(|| {
        LiftError::shape(format!("vm-op `{op_name}`"), "op argument is not an object")
    })?;
    for p in &args.properties {
        let ObjectPropertyKind::ObjectProperty(arg) = p else {
            return Err(LiftError::shape(
                format!("vm-op `{op_name}`"),
                "spread in op args",
            ));
        };
        let key = ast::key_name(&arg.key)
            .ok_or_else(|| LiftError::shape(format!("vm-op `{op_name}`"), "computed arg key"))?;
        map.insert(key.to_owned(), lift_value(&arg.value, desc, ctx, reset)?);
    }

    Ok(VmInstr(map))
}

/// Lift a value appearing inside a VM op (op args, path elements, align
/// / ref units, state-values). Recognizes compactc's structural shapes
/// before falling back to plain-literal recursion.
fn lift_value(
    e: &Expression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<RuntimeValue> {
    match ast::unparen(e) {
        Expression::ObjectExpression(o) => lift_object_value(o, desc, ctx, reset),
        Expression::ArrayExpression(a) => Ok(RuntimeValue::Array(
            a.elements
                .iter()
                .map(|el| lift_element_value(el, desc, ctx, reset))
                .collect::<Result<_>>()?,
        )),
        Expression::CallExpression(_) | Expression::StaticMemberExpression(_) => {
            lift_call_value(e, desc, ctx, reset)
        }
        Expression::BinaryExpression(b) if b.operator == BinaryOperator::Addition => {
            let mut map = BTreeMap::new();
            map.insert("vm".to_owned(), RuntimeValue::String("add".to_owned()));
            map.insert("left".to_owned(), lift_value(&b.left, desc, ctx, reset)?);
            map.insert("right".to_owned(), lift_value(&b.right, desc, ctx, reset)?);
            Ok(RuntimeValue::Object(map))
        }
        Expression::NumericLiteral(n) => ast::number_as(n.value)
            .map(RuntimeValue::Int)
            .ok_or_else(|| LiftError::shape("vm-op", "number is not an integer")),
        Expression::BigIntLiteral(b) => ast::bigint_to_i128(b.value.as_str())
            .map(RuntimeValue::Int)
            .ok_or_else(|| LiftError::shape("vm-op", "bigint out of i128 range")),
        Expression::BooleanLiteral(b) => Ok(RuntimeValue::Bool(b.value)),
        Expression::StringLiteral(s) => s
            .value
            .as_str()
            .map(|v| RuntimeValue::String(v.to_owned()))
            .ok_or_else(|| LiftError::lone_surrogate("vm-op value")),
        Expression::NullLiteral(_) => Ok(RuntimeValue::Null),
        Expression::Identifier(i) if i.name.as_str() == "undefined" => Ok(RuntimeValue::Null),
        other => Err(LiftError::shape(
            "vm-op value",
            format!("unsupported expression {other:?}"),
        )),
    }
}

fn lift_element_value(
    el: &ArrayExpressionElement<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<RuntimeValue> {
    match el {
        ArrayExpressionElement::ObjectExpression(o) => lift_object_value(o, desc, ctx, reset),
        ArrayExpressionElement::NumericLiteral(n) => ast::number_as(n.value)
            .map(RuntimeValue::Int)
            .ok_or_else(|| LiftError::shape("vm-op", "number is not an integer")),
        ArrayExpressionElement::BigIntLiteral(b) => ast::bigint_to_i128(b.value.as_str())
            .map(RuntimeValue::Int)
            .ok_or_else(|| LiftError::shape("vm-op", "bigint out of i128 range")),
        ArrayExpressionElement::StringLiteral(s) => s
            .value
            .as_str()
            .map(|v| RuntimeValue::String(v.to_owned()))
            .ok_or_else(|| LiftError::lone_surrogate("vm-op array element")),
        ArrayExpressionElement::BooleanLiteral(b) => Ok(RuntimeValue::Bool(b.value)),
        other => Err(LiftError::shape(
            "vm-op array element",
            format!("unsupported element {other:?}"),
        )),
    }
}

/// `parseInt(__compactRuntime.valueToBigInt(<unit>.value))` → value->int.
fn lift_value_to_int(
    call: &oxc_ast::ast::CallExpression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<RuntimeValue> {
    let vtb_call = ast::as_call(call_arg(call, 0)?)
        .ok_or_else(|| LiftError::shape("value->int", "parseInt arg not a call"))?;
    let inner = call_arg(vtb_call, 0)?;
    // strip the trailing `.value`.
    let unit = match ast::as_static_member(inner) {
        Some(m) if m.property.name.as_str() == "value" => &m.object,
        _ => inner,
    };
    let mut map = BTreeMap::new();
    map.insert(
        "vm".to_owned(),
        RuntimeValue::String("value->int".to_owned()),
    );
    map.insert("value".to_owned(), lift_value(unit, desc, ctx, reset)?);
    Ok(RuntimeValue::Object(map))
}

/// Call / member shapes: `StateValue.newCell(...)`, `newNull()`,
/// `leafHash(...)`, `runtimeCoinCommitment(...)`, `parseInt(valueToBigInt(...))`,
/// and the trailing `.encode()`.
fn lift_call_value(
    e: &Expression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<RuntimeValue> {
    if let Some(call) = ast::as_call(e)
        && ast::as_ident(&call.callee) == Some("parseInt")
    {
        return lift_value_to_int(call, desc, ctx, reset);
    }

    // `Number(__compactRuntime.maxAlignedSize(_descriptor_N.alignment()))`
    // → the largest encoding of that type, as `kernel.caller` sizes its
    // `concat`.
    if let Some(call) = ast::as_call(e)
        && ast::as_ident(&call.callee) == Some("Number")
    {
        return lift_max_sizeof(call, desc);
    }

    // `<inner>.encode()` — strip.
    if let Some(member) = ast::as_static_member(e)
        && member.property.name.as_str() == "encode"
    {
        // The encode target is `newCell(...)` / `newNull(...)`.
        return lift_value(&member.object, desc, ctx, reset);
    }
    let call = ast::as_call(e)
        .ok_or_else(|| LiftError::shape("vm-op value", "unsupported member/call"))?;

    // `<callee>.encode()` / `<chain>.arrayPush(v)` — the callee's object
    // is itself a call (the StateValue ctor / array chain).
    if let Some(member) = ast::as_static_member(&call.callee) {
        match member.property.name.as_str() {
            "encode" => return lift_value(&member.object, desc, ctx, reset),
            // `newArray().arrayPush(a).arrayPush(b)…` → a state-value array.
            "arrayPush" => return lift_state_array(call, desc, ctx, reset),
            _ => {}
        }
    }

    let chain = ast::member_chain(&call.callee)
        .ok_or_else(|| LiftError::shape("vm-op value", "call callee not a member chain"))?;

    match chain.as_slice() {
        ["__compactRuntime", "StateValue", "newArray"] => Ok(state_value(
            "array",
            [("values", RuntimeValue::Array(Vec::new()))],
        )),
        // `newMap(new StateMap().insert(k, v)…)` → a state-value map.
        ["__compactRuntime", "StateValue", "newMap"] => {
            let entries = lift_map_entries(call_arg(call, 0)?, desc, ctx, reset)?;
            Ok(state_value(
                "map",
                [("entries", RuntimeValue::Array(entries))],
            ))
        }
        // `newBoundedMerkleTree(new StateBoundedMerkleTree(depth).update(k, v)…)`.
        ["__compactRuntime", "StateValue", "newBoundedMerkleTree"] => {
            let (depth, entries) = lift_merkle_tree(call_arg(call, 0)?, desc, ctx, reset)?;
            Ok(state_value(
                "merkle-tree",
                [
                    ("depth", RuntimeValue::Int(i128::from(depth))),
                    ("entries", RuntimeValue::Array(entries)),
                ],
            ))
        }
        ["__compactRuntime", "StateValue", "newCell"] => Ok(state_value(
            "cell",
            [("value", lift_value(call_arg(call, 0)?, desc, ctx, reset)?)],
        )),
        ["__compactRuntime", "StateValue", "newNull"] => Ok(state_value("null", [])),
        // `alignedConcat(a, b, …)` → one aligned value of the parts in
        // order, as a kernel op builds a compound key such as a claimed
        // unshielded spend's (token type, recipient).
        ["__compactRuntime", "alignedConcat"] => {
            let values = (0..call.arguments.len())
                .map(|i| lift_value(call_arg(call, i)?, desc, ctx, reset))
                .collect::<Result<Vec<_>>>()?;
            let mut map = BTreeMap::new();
            map.insert(
                "vm".to_owned(),
                RuntimeValue::String("aligned-concat".to_owned()),
            );
            map.insert("values".to_owned(), RuntimeValue::Array(values));
            Ok(RuntimeValue::Object(map))
        }
        ["__compactRuntime", "leafHash"] => {
            let inner = call_arg(call, 0)?;
            let mut map = BTreeMap::new();
            map.insert(
                "vm".to_owned(),
                RuntimeValue::String("leaf-hash".to_owned()),
            );
            map.insert("value".to_owned(), lift_value(inner, desc, ctx, reset)?);
            Ok(RuntimeValue::Object(map))
        }
        ["__compactRuntime", "runtimeCoinCommitment"] => {
            let coin = lift_value(call_arg(call, 0)?, desc, ctx, reset)?;
            let recipient = lift_value(call_arg(call, 1)?, desc, ctx, reset)?;
            let mut map = BTreeMap::new();
            map.insert(
                "vm".to_owned(),
                RuntimeValue::String("coin-commit".to_owned()),
            );
            map.insert("coin".to_owned(), coin);
            map.insert("recipient".to_owned(), recipient);
            Ok(RuntimeValue::Object(map))
        }
        other => Err(LiftError::Unsupported {
            kind: "vm-op value".into(),
            name: other.join("."),
            detail: "unrecognized StateValue / runtime call".into(),
        }),
    }
}

/// `{ vm: "state-value", kind, …fields }`.
fn state_value<const N: usize>(kind: &str, fields: [(&str, RuntimeValue); N]) -> RuntimeValue {
    let mut map = BTreeMap::new();
    map.insert(
        "vm".to_owned(),
        RuntimeValue::String("state-value".to_owned()),
    );
    map.insert("kind".to_owned(), RuntimeValue::String(kind.to_owned()));
    for (k, v) in fields {
        map.insert(k.to_owned(), v);
    }
    RuntimeValue::Object(map)
}

/// `newArray().arrayPush(a).arrayPush(b)…` → a state-value array. The
/// chain is walked outermost-first and reversed to source order.
fn lift_state_array(
    call: &oxc_ast::ast::CallExpression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<RuntimeValue> {
    let mut values = Vec::new();
    let mut cur = call;
    loop {
        // `<obj>.arrayPush(v)`
        let v = call_arg(cur, 0)?;
        values.push(lift_value(v, desc, ctx, reset)?);
        let member = ast::as_static_member(&cur.callee)
            .ok_or_else(|| LiftError::shape("state array", "arrayPush callee"))?;
        match ast::as_call(&member.object) {
            Some(inner)
                if ast::as_static_member(&inner.callee)
                    .is_some_and(|m| m.property.name.as_str() == "arrayPush") =>
            {
                cur = inner;
            }
            // Reached the `newArray()` base.
            _ => break,
        }
    }
    values.reverse();
    Ok(state_value(
        "array",
        [("values", RuntimeValue::Array(values))],
    ))
}

/// `new StateMap().insert(k, v)…` → the map entries (`[]` when empty).
fn lift_map_entries(
    e: &Expression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<Vec<RuntimeValue>> {
    match ast::unparen(e) {
        // `new StateMap()` — empty base.
        Expression::NewExpression(_) => Ok(Vec::new()),
        Expression::CallExpression(call) => {
            let member = ast::as_static_member(&call.callee)
                .ok_or_else(|| LiftError::shape("state map", "non-member call"))?;
            if member.property.name.as_str() != "insert" {
                return Err(LiftError::shape("state map", "expected `.insert`"));
            }
            let mut entries = lift_map_entries(&member.object, desc, ctx, reset)?;
            let key = lift_value(call_arg(call, 0)?, desc, ctx, reset)?;
            let value = lift_value(call_arg(call, 1)?, desc, ctx, reset)?;
            entries.push(RuntimeValue::Object(
                [("key".to_owned(), key), ("value".to_owned(), value)]
                    .into_iter()
                    .collect(),
            ));
            Ok(entries)
        }
        other => Err(LiftError::shape(
            "state map",
            format!("unsupported {other:?}"),
        )),
    }
}

/// `new StateBoundedMerkleTree(depth).update(k, v)…` → `(depth, entries)`.
fn lift_merkle_tree(
    e: &Expression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<(u32, Vec<RuntimeValue>)> {
    match ast::unparen(e) {
        Expression::NewExpression(n) => {
            let depth = n
                .arguments
                .first()
                .and_then(ast::arg_as_int)
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| LiftError::shape("merkle tree", "missing depth"))?;
            Ok((depth, Vec::new()))
        }
        Expression::CallExpression(call) => {
            let member = ast::as_static_member(&call.callee)
                .ok_or_else(|| LiftError::shape("merkle tree", "non-member call"))?;
            if member.property.name.as_str() != "update" {
                return Err(LiftError::shape("merkle tree", "expected `.update`"));
            }
            let (depth, mut entries) = lift_merkle_tree(&member.object, desc, ctx, reset)?;
            let key = lift_value(call_arg(call, 0)?, desc, ctx, reset)?;
            let value = lift_value(call_arg(call, 1)?, desc, ctx, reset)?;
            entries.push(RuntimeValue::Object(
                [("key".to_owned(), key), ("value".to_owned(), value)]
                    .into_iter()
                    .collect(),
            ));
            Ok((depth, entries))
        }
        other => Err(LiftError::shape(
            "merkle tree",
            format!("unsupported {other:?}"),
        )),
    }
}

fn lift_object_value(
    o: &ObjectExpression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<RuntimeValue> {
    // Path wrapper: `{ tag: 'value', value: <align/ref unit> }`.
    if ast::has_exact_keys_2(o, "tag", "value")
        && let Some(Expression::StringLiteral(tag)) = ast::prop(o, "tag").map(ast::unparen)
        && tag.value.as_str() == Some("value")
    {
        let inner = ast::prop(o, "value")
            .ok_or_else(|| LiftError::shape("path element", "missing `value`"))?;
        return lift_value(inner, desc, ctx, reset);
    }

    // Runtime-stack path element: `{ tag: 'stack' }` → `MoonIr`'s
    // `"@stack"` marker for a path index taken from the VM stack.
    if ast::has_exact_keys_1(o, "tag")
        && let Some(Expression::StringLiteral(tag)) = ast::prop(o, "tag").map(ast::unparen)
        && tag.value.as_str() == Some("stack")
    {
        return Ok(RuntimeValue::String("@stack".to_owned()));
    }

    // Align / ref unit: `{ value: D.toValue(X), alignment: D.alignment() }`.
    if ast::has_exact_keys_2(o, "alignment", "value") {
        return lift_align_or_ref(o, desc, ctx, reset);
    }

    // Plain object → recurse each property.
    let mut map = BTreeMap::new();
    for p in &o.properties {
        let ObjectPropertyKind::ObjectProperty(op) = p else {
            return Err(LiftError::shape("vm-op object", "spread property"));
        };
        let key = ast::key_name(&op.key)
            .ok_or_else(|| LiftError::shape("vm-op object", "computed key"))?;
        map.insert(key.to_owned(), lift_value(&op.value, desc, ctx, reset)?);
    }
    Ok(RuntimeValue::Object(map))
}

/// `{ value: _descriptor_N.toValue(X), alignment: _descriptor_N.alignment() }`.
/// A bigint-literal `X` is a navigation index → `align`; anything else
/// is a runtime value → `ref` (descriptor type + value expression).
fn lift_align_or_ref(
    o: &ObjectExpression<'_>,
    desc: &Descriptors,
    ctx: Option<&LiftCtx<'_>>,
    reset: bool,
) -> Result<RuntimeValue> {
    let value_call = ast::prop(o, "value")
        .and_then(ast::as_call)
        .ok_or_else(|| LiftError::shape("align/ref", "`value` is not a toValue call"))?;
    let chain = ast::member_chain(&value_call.callee)
        .ok_or_else(|| LiftError::shape("align/ref", "toValue callee not a member chain"))?;
    let descriptor_id = chain
        .first()
        .and_then(|h| ast::descriptor_id(h))
        .ok_or_else(|| LiftError::shape("align/ref", "callee head not a `_descriptor_N`"))?;
    if chain.last() != Some(&"toValue") {
        return Err(LiftError::shape(
            "align/ref",
            format!(
                "expected `.toValue`, got `.{}`",
                chain.last().copied().unwrap_or("")
            ),
        ));
    }
    let arg = value_call
        .arguments
        .first()
        .ok_or_else(|| LiftError::shape("align/ref", "toValue has no argument"))?;

    // bigint literal of an unsigned type → align (a navigation index or
    // an ADT template's immediate, both spelled with a byte width). Any
    // field literal (native or foreign curve) is a value of the cell's
    // type, so it takes the default / ref path below.
    if let Argument::BigIntLiteral(b) = arg
        && desc
            .get(descriptor_id)
            .and_then(|td| FieldType::of_descriptor(crate::types::unwrap_alias(td)))
            .is_none()
    {
        let literal = ast::bigint_to_i128(b.value.as_str())
            .ok_or_else(|| LiftError::shape("align", "index bigint out of range"))?;
        let bytes = desc.scalar_align(descriptor_id).ok_or_else(|| {
            LiftError::shape(
                "align",
                format!("_descriptor_{descriptor_id} has no scalar alignment"),
            )
        })?;
        let mut map = BTreeMap::new();
        map.insert("vm".to_owned(), RuntimeValue::String("align".to_owned()));
        map.insert("bytes".to_owned(), RuntimeValue::Int(i128::from(bytes)));
        map.insert("value".to_owned(), RuntimeValue::Int(literal));
        return Ok(RuntimeValue::Object(map));
    }

    let descriptor = desc.get(descriptor_id).ok_or_else(|| {
        LiftError::shape("ref", format!("unresolved _descriptor_{descriptor_id}"))
    })?;

    // A value that equals its type's default lowers to a typed `vm:null`
    // rather than a `ref` materializing it: the field-reset write in the
    // constructor, and the `(rt-null T)` a ledger operation's VM code
    // pushes (`kernel.caller`'s `none`). Outside a reset, compactc binds
    // every other value to a temp, so only a literal can be that default.
    let literal_arg = !matches!(
        arg,
        Argument::Identifier(_)
            | Argument::BooleanLiteral(_)
            | Argument::NumericLiteral(_)
            | Argument::BigIntLiteral(_)
            | Argument::StringLiteral(_)
    );
    if (reset || literal_arg)
        && let Some(arg_expr) = arg.as_expression()
        && is_js_default(ast::unparen(arg_expr), descriptor)
    {
        let mut map = BTreeMap::new();
        map.insert("vm".to_owned(), RuntimeValue::String("null".to_owned()));
        let type_val = desc
            .value_of(descriptor_id)
            .cloned()
            .unwrap_or_else(|| descriptor_to_value(descriptor));
        map.insert("type".to_owned(), type_val);
        return Ok(RuntimeValue::Object(map));
    }

    // otherwise → ref (descriptor type + the value as an IR expression)
    let type_value = desc
        .value_of(descriptor_id)
        .cloned()
        .unwrap_or_else(|| descriptor_to_value(descriptor));
    let value_expr = enum_variant_name(descriptor, lift_arg_expr_value(arg, descriptor, ctx)?);
    let mut map = BTreeMap::new();
    map.insert("vm".to_owned(), RuntimeValue::String("ref".to_owned()));
    map.insert("type".to_owned(), type_value);
    map.insert("value".to_owned(), value_expr);
    Ok(RuntimeValue::Object(map))
}

/// The JS writes an enum value as its variant index; `MoonIr` spells a
/// literal enum value by variant name.
fn enum_variant_name(descriptor: &TypeDescriptor, value: RuntimeValue) -> RuntimeValue {
    let TypeDescriptor::Enum { elements, .. } = crate::types::unwrap_alias(descriptor) else {
        return value;
    };
    let index = value
        .get("value")
        .filter(|_| value.get("expr").and_then(RuntimeValue::as_str) == Some("literal"))
        .and_then(RuntimeValue::as_i128)
        .and_then(|i| usize::try_from(i).ok());
    match index.and_then(|i| elements.get(i)) {
        Some(name) => {
            let mut map = BTreeMap::new();
            map.insert(
                "expr".to_owned(),
                RuntimeValue::String("literal".to_owned()),
            );
            map.insert("value".to_owned(), RuntimeValue::String(name.clone()));
            RuntimeValue::Object(map)
        }
        None => value,
    }
}

/// The `toValue` argument of a `ref` unit as an IR-expression value
/// (`{expr:"var", name}` / `{expr:"literal", value}` / lifted expression).
fn lift_arg_expr_value(
    arg: &Argument<'_>,
    descriptor: &TypeDescriptor,
    ctx: Option<&LiftCtx<'_>>,
) -> Result<RuntimeValue> {
    let expr_obj = |fields: [(&str, RuntimeValue); 2]| {
        let mut m = BTreeMap::new();
        for (k, v) in fields {
            m.insert(k.to_owned(), v);
        }
        RuntimeValue::Object(m)
    };
    let literal = |v: RuntimeValue| {
        expr_obj([
            ("expr", RuntimeValue::String("literal".to_owned())),
            ("value", v),
        ])
    };
    if let TypeDescriptor::Enum { elements, .. } = crate::types::unwrap_alias(descriptor)
        && let Some(idx) = ast::arg_as_int(arg).and_then(|i| usize::try_from(i).ok())
        && let Some(variant) = elements.get(idx)
    {
        return Ok(literal(RuntimeValue::String(variant.clone())));
    }
    match arg {
        Argument::Identifier(i) => Ok(expr_obj([
            ("expr", RuntimeValue::String("var".to_owned())),
            ("name", RuntimeValue::String(i.name.as_str().to_owned())),
        ])),
        Argument::BooleanLiteral(b) => Ok(literal(RuntimeValue::Bool(b.value))),
        Argument::NumericLiteral(n) => ast::number_as(n.value)
            .map(|i| literal(RuntimeValue::Int(i)))
            .ok_or_else(|| LiftError::shape("ref value", "number is not an integer")),
        Argument::BigIntLiteral(b) => Ok(literal(match ast::bigint_to_i128(b.value.as_str()) {
            Some(i) => RuntimeValue::Int(i),
            None => RuntimeValue::String(b.value.as_str().to_owned()),
        })),
        Argument::StringLiteral(s) => s
            .value
            .as_str()
            .map(|v| literal(RuntimeValue::String(v.to_owned())))
            .ok_or_else(|| LiftError::lone_surrogate("ref value")),
        // An emit's payload is the one operand compactc writes as an
        // expression; the emit evaluates it into a local the ops read.
        _ if ctx.is_some_and(|c| c.emit) => Ok(expr_obj([
            ("expr", RuntimeValue::String("var".to_owned())),
            (
                "name",
                RuntimeValue::String(moonproof_ir::EMIT_PAYLOAD_VAR.to_owned()),
            ),
        ])),
        other => match other.as_expression().and_then(byte_literal) {
            Some(bytes) => Ok(literal(RuntimeValue::Bytes(bytes))),
            None => Err(LiftError::Unsupported {
                kind: "ref value".into(),
                name: format!("{other:?}"),
                detail: "a ledger operand that is neither a local nor a constant".into(),
            }),
        },
    }
}

fn lift_max_sizeof(
    call: &oxc_ast::ast::CallExpression<'_>,
    desc: &Descriptors,
) -> Result<RuntimeValue> {
    let sized = ast::as_call(call_arg(call, 0)?)
        .ok_or_else(|| LiftError::shape("max-sizeof", "Number arg not a call"))?;
    if ast::member_chain(&sized.callee).as_deref()
        != Some(&["__compactRuntime", "maxAlignedSize"][..])
    {
        return Err(LiftError::shape(
            "max-sizeof",
            "Number arg is not maxAlignedSize",
        ));
    }
    let alignment = ast::as_call(call_arg(sized, 0)?)
        .ok_or_else(|| LiftError::shape("max-sizeof", "maxAlignedSize arg not a call"))?;
    let id = match ast::member_chain(&alignment.callee).as_deref() {
        Some([head, "alignment"]) => ast::descriptor_id(head),
        _ => None,
    }
    .ok_or_else(|| LiftError::shape("max-sizeof", "expected `_descriptor_N.alignment()`"))?;
    let ty = desc
        .get(id)
        .ok_or_else(|| LiftError::shape("max-sizeof", format!("unknown _descriptor_{id}")))?;
    let mut map = BTreeMap::new();
    map.insert(
        "vm".to_owned(),
        RuntimeValue::String("max-sizeof".to_owned()),
    );
    map.insert(
        "type".to_owned(),
        crate::value_encode::descriptor_to_value(ty),
    );
    Ok(RuntimeValue::Object(map))
}

fn call_arg<'a, 'b>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
    idx: usize,
) -> Result<&'b Expression<'a>> {
    call.arguments
        .get(idx)
        .and_then(|a| a.as_expression())
        .ok_or_else(|| LiftError::shape("vm-op value", "missing/spread call argument"))
}

/// Does the JS expression `e` equal the default value of `td`? Used to
/// recognize a field-reset write (which materializes the default) and
/// lower it to a typed `vm:null`.
fn is_js_default(e: &Expression<'_>, td: &TypeDescriptor) -> bool {
    use moonproof_ir::ir::TypeDescriptor as T;
    match crate::types::unwrap_alias(td) {
        T::Boolean => matches!(e, Expression::BooleanLiteral(b) if !b.value),
        T::Field
        | T::JubjubScalar
        | T::Secp256k1Base
        | T::Secp256k1Scalar
        | T::Secp256r1Base
        | T::Secp256r1Scalar
        | T::Curve25519Base
        | T::Curve25519Scalar
        | T::Uint { .. }
        | T::Counter
        | T::Enum { .. } => is_js_zero(e),
        T::Bytes { length } => is_zero_bytes(e, *length),
        T::Opaque { ts_type } if ts_type == "string" => {
            matches!(e, Expression::StringLiteral(s) if s.value.is_empty())
        }
        T::Opaque { ts_type } if ts_type == "Uint8Array" => is_zero_bytes(e, 0),
        T::Struct { elements, .. } => ast::as_object(e).is_some_and(|obj| {
            elements.iter().all(|f| {
                ast::prop(obj, &f.name)
                    .is_some_and(|v| is_js_default(ast::unparen(v), &f.field_type))
            })
        }),
        // print-typescript.ss writes a point's default as an object
        // literal: `{x: 0n, y: 1n}` on the twisted-Edwards curves,
        // `{x: 0n, y: 0n, identity: true}` on the secp curves.
        T::JubjubPoint | T::Curve25519Point => ast::as_object(e).is_some_and(|obj| {
            ast::has_exact_keys_2(obj, "x", "y")
                && ast::prop(obj, "x").is_some_and(|v| is_js_zero(ast::unparen(v)))
                && ast::prop(obj, "y").is_some_and(|v| is_js_one(ast::unparen(v)))
        }),
        T::Secp256k1Point | T::Secp256r1Point => ast::as_object(e).is_some_and(|obj| {
            ast::has_exact_keys_3(obj, "identity", "x", "y")
                && ast::prop(obj, "identity").is_some_and(
                    |v| matches!(ast::unparen(v), Expression::BooleanLiteral(b) if b.value),
                )
                && ast::prop(obj, "x").is_some_and(|v| is_js_zero(ast::unparen(v)))
                && ast::prop(obj, "y").is_some_and(|v| is_js_zero(ast::unparen(v)))
        }),
        T::Tuple { types } => ast::as_array(e).is_some_and(|arr| {
            arr.elements.len() == types.len()
                && arr.elements.iter().zip(types).all(|(el, ty)| match el {
                    ArrayExpressionElement::SpreadElement(_)
                    | ArrayExpressionElement::Elision(_) => false,
                    other => other
                        .as_expression()
                        .is_some_and(|x| is_js_default(ast::unparen(x), ty)),
                })
        }),
        T::Vector { length, elt_type } => {
            let is_array_lit = ast::as_array(e).is_some_and(|arr| {
                arr.elements.len() == *length as usize
                    && arr.elements.iter().all(|el| match el {
                        ArrayExpressionElement::SpreadElement(_)
                        | ArrayExpressionElement::Elision(_) => false,
                        other => other
                            .as_expression()
                            .is_some_and(|x| is_js_default(ast::unparen(x), elt_type)),
                    })
            });
            let is_array_fill = ast::as_call(e).is_some_and(|call| {
                ast::as_static_member(&call.callee).is_some_and(|m| {
                    m.property.name.as_str() == "fill"
                        && ast::as_new(&m.object).is_some_and(|n| {
                            ast::as_ident(&n.callee) == Some("Array")
                                && n.arguments
                                    .first()
                                    .and_then(ast::arg_as_int)
                                    .and_then(|v| u32::try_from(v).ok())
                                    == Some(*length)
                        })
                }) && call
                    .arguments
                    .first()
                    .and_then(Argument::as_expression)
                    .is_some_and(|v| is_js_default(ast::unparen(v), elt_type))
            });
            is_array_lit || is_array_fill
        }
        _ => false,
    }
}

/// `new Uint8Array([b, …])`, a byte-string constant.
fn byte_literal(e: &Expression<'_>) -> Option<Vec<u8>> {
    let n = ast::as_new(ast::unparen(e))?;
    if ast::as_ident(&n.callee) != Some("Uint8Array") {
        return None;
    }
    let Some(Argument::ArrayExpression(arr)) = n.arguments.first() else {
        return None;
    };
    arr.elements
        .iter()
        .map(|el| match el {
            ArrayExpressionElement::NumericLiteral(b) => ast::number_as::<u8>(b.value),
            _ => None,
        })
        .collect()
}

fn is_js_zero(e: &Expression<'_>) -> bool {
    match e {
        Expression::NumericLiteral(n) => n.value == 0.0,
        Expression::BigIntLiteral(b) => b.value.as_str() == "0",
        _ => false,
    }
}

fn is_js_one(e: &Expression<'_>) -> bool {
    matches!(e, Expression::BigIntLiteral(b) if b.value.as_str() == "1")
}

/// `new Uint8Array(N)` (zero-filled) or `new Uint8Array([0, …])`.
fn is_zero_bytes(e: &Expression<'_>, length: u32) -> bool {
    let Expression::NewExpression(n) = e else {
        return false;
    };
    if ast::as_ident(&n.callee) != Some("Uint8Array") {
        return false;
    }
    match n.arguments.first() {
        Some(Argument::NumericLiteral(len)) => ast::number_as::<u32>(len.value) == Some(length),
        Some(Argument::ArrayExpression(arr)) => {
            arr.elements.len() == length as usize
                && arr.elements.iter().all(
                    |el| matches!(el, ArrayExpressionElement::NumericLiteral(b) if b.value == 0.0),
                )
        }
        _ => false,
    }
}
