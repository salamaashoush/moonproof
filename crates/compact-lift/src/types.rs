//! Type utilities for the inference pass: per-type default values and
//! struct field lookup.
//!
//! The TS backend erases `default<T>` into its concrete literal form
//! (`default<ContractAddress>` → `{ bytes: new Uint8Array(32) }`), so the
//! lifter first produces the literal/`new` form, then — once the expected
//! type is known — recognizes a value equal to that type's default and
//! rewrites it to a `default` node. [`is_default`] performs that match.

use moonproof_runtime_ir::RuntimeValue;
use moonproof_runtime_ir::ir::{Expression, StructField, TupleItem, TypeDescriptor};

/// Field list of a struct (after unwrapping aliases).
#[must_use]
pub fn struct_fields(desc: &TypeDescriptor) -> Option<&[StructField]> {
    match unwrap_alias(desc) {
        TypeDescriptor::Struct { elements, .. } => Some(elements),
        _ => None,
    }
}

/// Composite types whose `default<T>` the compiler emits as a `default`
/// node (rather than a plain scalar literal).
#[must_use]
pub fn is_composite(desc: &TypeDescriptor) -> bool {
    matches!(
        unwrap_alias(desc),
        TypeDescriptor::Struct { .. }
            | TypeDescriptor::Vector { .. }
            | TypeDescriptor::Tuple { .. }
            | TypeDescriptor::JubjubPoint
            | TypeDescriptor::Secp256k1Point
            | TypeDescriptor::Secp256r1Point
            | TypeDescriptor::Curve25519Point
    )
}

#[must_use]
pub fn unwrap_alias(desc: &TypeDescriptor) -> &TypeDescriptor {
    match desc {
        TypeDescriptor::Alias { of, .. } => unwrap_alias(of),
        other => other,
    }
}

/// Does `expr` equal the default value of `desc`, as the TS backend would
/// have emitted it? This is what lets the inference pass turn an erased
/// default literal back into a `default` node.
#[must_use]
pub fn is_default(expr: &Expression, desc: &TypeDescriptor) -> bool {
    matches_default(expr, desc, false)
}

/// [`is_default`], also accepting sub-values already recognized as
/// `default` nodes.
#[must_use]
pub fn is_default_of_defaults(expr: &Expression, desc: &TypeDescriptor) -> bool {
    matches_default(expr, desc, true)
}

fn matches_default(expr: &Expression, desc: &TypeDescriptor, nested: bool) -> bool {
    if nested && let Expression::Default { of_type } = expr {
        return unwrap_alias(of_type) == unwrap_alias(desc);
    }
    match unwrap_alias(desc) {
        TypeDescriptor::Boolean => {
            matches!(
                expr,
                Expression::Literal {
                    value: RuntimeValue::Bool(false)
                }
            )
        }
        TypeDescriptor::Field
        | TypeDescriptor::Uint { .. }
        | TypeDescriptor::Counter
        | TypeDescriptor::Enum { .. } => {
            matches!(
                expr,
                Expression::Literal {
                    value: RuntimeValue::Int(0)
                }
            )
        }
        TypeDescriptor::Bytes { length } => match expr {
            Expression::Literal {
                value: RuntimeValue::Bytes(b),
            } => b.len() == *length as usize && b.iter().all(|&x| x == 0),
            _ => false,
        },
        TypeDescriptor::Struct { elements, .. } => match expr {
            Expression::New { arguments, .. } => {
                arguments.len() == elements.len()
                    && arguments
                        .iter()
                        .zip(elements)
                        .all(|(a, f)| matches_default(a, &f.field_type, nested))
            }
            _ => false,
        },
        TypeDescriptor::Vector { length, elt_type } => match expr {
            Expression::Tuple { items } | Expression::Vector { items } => {
                items.len() == *length as usize
                    && items
                        .iter()
                        .all(|i| matches_default(&i.value, elt_type, nested))
            }
            _ => false,
        },
        TypeDescriptor::Tuple { types } => match expr {
            Expression::Tuple { items } => {
                items.len() == types.len()
                    && items
                        .iter()
                        .zip(types)
                        .all(|(i, t)| matches_default(&i.value, t, nested))
            }
            _ => false,
        },
        // print-typescript.ss writes a curve point's default as an
        // object literal: the twisted-Edwards identity `{x: 0n, y: 1n}`
        // for jubjub and Curve25519, and for the secp curves
        // `{x: 0n, y: 0n, identity: true}`.
        TypeDescriptor::JubjubPoint | TypeDescriptor::Curve25519Point => {
            matches!(expr, Expression::New { arguments, .. }
            if matches!(arguments.as_slice(), [
                Expression::Literal { value: RuntimeValue::Int(0) },
                Expression::Literal { value: RuntimeValue::Int(1) },
            ]))
        }
        TypeDescriptor::Secp256k1Point | TypeDescriptor::Secp256r1Point => {
            matches!(expr, Expression::New { arguments, .. }
            if matches!(arguments.as_slice(), [
                Expression::Literal { value: RuntimeValue::Int(0) },
                Expression::Literal { value: RuntimeValue::Int(0) },
                Expression::Literal { value: RuntimeValue::Bool(true) },
            ]))
        }
        // Opaque / Map / Set / tree types have no inline default literal.
        _ => false,
    }
}

/// Build the IR `default` value of `desc` directly (used when emitting a
/// recognized default — `{expr:"default", type:T}`).
#[must_use]
pub fn default_node(desc: &TypeDescriptor) -> Expression {
    Expression::Default {
        of_type: desc.clone(),
    }
}

/// Construct a `Tuple` item wrapper for a single value.
#[must_use]
pub fn single(value: Expression) -> TupleItem {
    TupleItem {
        kind: "single".to_owned(),
        length: None,
        value,
    }
}
