//! Small read-only accessors over the OXC AST. The stock compactc emit
//! only uses a narrow slice of JS (object/array literals, `new`/call
//! expressions, member chains, numeric/bigint/string/bool literals), so
//! these helpers cover exactly that slice and return `None` for anything
//! else — the caller turns `None` into a precise [`crate::LiftError`].
//!
//! `Expression`, `Argument`, and `ArrayExpressionElement` are distinct
//! OXC enums that share the same variant names + payloads (via OXC's
//! `inherit_variants!`). There is no safe cross-enum borrow, so rather
//! than convert, each accessor matches the enum it is handed. Shared
//! per-node helpers (`bigint_to_i128`, …) avoid duplicating leaf logic.

use oxc_ast::ast::{
    Argument, ArrayExpression, CallExpression, Expression, NewExpression, ObjectExpression,
    PropertyKey, StaticMemberExpression,
};

/// Strip the wrappers that carry no IR meaning: redundant parentheses
/// (`(expr)`) and `await`.
///
/// compactc 0.33 emits circuits as `async` and awaits every nested
/// circuit call, so an `await` sits between the statement and the call
/// shape each matcher below is looking for. The awaited expression *is*
/// the value, so peeling it here keeps every `as_call` / `as_object` /
/// … caller working unchanged.
pub fn unparen<'a, 'b>(e: &'b Expression<'a>) -> &'b Expression<'a> {
    match e {
        Expression::ParenthesizedExpression(p) => unparen(&p.expression),
        Expression::AwaitExpression(a) => unparen(&a.argument),
        other => other,
    }
}

pub fn as_object<'a, 'b>(e: &'b Expression<'a>) -> Option<&'b ObjectExpression<'a>> {
    match unparen(e) {
        Expression::ObjectExpression(o) => Some(o),
        _ => None,
    }
}

pub fn as_array<'a, 'b>(e: &'b Expression<'a>) -> Option<&'b ArrayExpression<'a>> {
    match unparen(e) {
        Expression::ArrayExpression(a) => Some(a),
        _ => None,
    }
}

pub fn as_call<'a, 'b>(e: &'b Expression<'a>) -> Option<&'b CallExpression<'a>> {
    match unparen(e) {
        Expression::CallExpression(c) => Some(c),
        _ => None,
    }
}

pub fn as_new<'a, 'b>(e: &'b Expression<'a>) -> Option<&'b NewExpression<'a>> {
    match unparen(e) {
        Expression::NewExpression(n) => Some(n),
        _ => None,
    }
}

pub fn as_static_member<'a, 'b>(e: &'b Expression<'a>) -> Option<&'b StaticMemberExpression<'a>> {
    match unparen(e) {
        Expression::StaticMemberExpression(m) => Some(m),
        _ => None,
    }
}

/// `foo` → `Some("foo")` for a bare identifier reference.
pub fn as_ident<'b>(e: &'b Expression<'_>) -> Option<&'b str> {
    match unparen(e) {
        Expression::Identifier(i) => Some(i.name.as_str()),
        _ => None,
    }
}

/// The dotted identifier chain of a static-member / identifier
/// expression, e.g. `__compactRuntime.StateValue.newCell` →
/// `["__compactRuntime", "StateValue", "newCell"]`. `None` if any link
/// is not a plain identifier / static-member.
pub fn member_chain<'b>(e: &'b Expression<'_>) -> Option<Vec<&'b str>> {
    fn walk<'b>(e: &'b Expression<'_>, out: &mut Vec<&'b str>) -> bool {
        match unparen(e) {
            Expression::Identifier(i) => {
                out.push(i.name.as_str());
                true
            }
            Expression::StaticMemberExpression(m) => {
                if !walk(&m.object, out) {
                    return false;
                }
                out.push(m.property.name.as_str());
                true
            }
            _ => false,
        }
    }
    let mut out = Vec::new();
    if walk(e, &mut out) { Some(out) } else { None }
}

/// Property-key name for both `{ foo: … }` (identifier) and
/// `{ "foo": … }` (string-literal) keys. Computed keys, and string keys
/// holding a lone surrogate, return `None`.
pub fn key_name<'b>(key: &'b PropertyKey<'_>) -> Option<&'b str> {
    match key {
        PropertyKey::StaticIdentifier(id) => Some(id.name.as_str()),
        PropertyKey::StringLiteral(s) => s.value.as_str(),
        _ => None,
    }
}

/// Look up `obj[name]` (the value expression), ignoring spread props.
pub fn prop<'a, 'b>(obj: &'b ObjectExpression<'a>, name: &str) -> Option<&'b Expression<'a>> {
    obj.properties.iter().find_map(|p| match p {
        oxc_ast::ast::ObjectPropertyKind::ObjectProperty(op) => {
            (key_name(&op.key) == Some(name)).then_some(&op.value)
        }
        oxc_ast::ast::ObjectPropertyKind::SpreadProperty(_) => None,
    })
}

/// Sorted set of an object's own (non-spread) property-key names — used
/// to recognize a literal by its exact key set.
pub fn key_set<'b>(obj: &'b ObjectExpression<'_>) -> Vec<&'b str> {
    let mut keys: Vec<&'b str> = obj
        .properties
        .iter()
        .filter_map(|p| match p {
            oxc_ast::ast::ObjectPropertyKind::ObjectProperty(op) => key_name(&op.key),
            oxc_ast::ast::ObjectPropertyKind::SpreadProperty(_) => None,
        })
        .collect();
    keys.sort_unstable();
    keys
}

/// `_descriptor_5` → `Some(5)`.
pub fn descriptor_id(name: &str) -> Option<usize> {
    name.strip_prefix("_descriptor_")?.parse().ok()
}

/// Parse a `BigIntLiteral`'s base-10 value string into `i128`.
pub fn bigint_to_i128(value: &str) -> Option<i128> {
    value.parse().ok()
}

/// Exact value of a JS number literal as `T`, or `None` when it has a
/// fractional part or does not fit in `T`.
pub fn number_as<T: TryFrom<i128>>(value: f64) -> Option<T> {
    const I128_BOUND: f64 = 170_141_183_460_469_231_731_687_303_715_884_105_728.0;
    if value.fract() != 0.0 || !(-I128_BOUND..I128_BOUND).contains(&value) {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "value is integral and within i128's range, checked above"
    )]
    let int = value as i128;
    T::try_from(int).ok()
}

// ---- Argument accessors (constructor / call positional args) ----

/// Integer value of an `Argument` that is a numeric or bigint literal.
pub fn arg_as_int(arg: &Argument<'_>) -> Option<i128> {
    match arg {
        Argument::NumericLiteral(n) => number_as(n.value),
        Argument::BigIntLiteral(b) => bigint_to_i128(b.value.as_str()),
        _ => None,
    }
}

/// Identifier name of an `Argument` that is a bare identifier.
pub fn arg_as_ident<'b>(arg: &'b Argument<'_>) -> Option<&'b str> {
    match arg {
        Argument::Identifier(i) => Some(i.name.as_str()),
        _ => None,
    }
}

/// Base-10 digit string of an `Argument` that is a bigint literal
/// (`255n`). Kept as a string so values wider than `i128` (e.g. a
/// `Uint<128>` maxval of `2^128 − 1`) survive into the 256-bit
/// [`moonproof_runtime_ir::ir::IntLit`].
pub fn arg_as_bigint_str<'b>(arg: &'b Argument<'_>) -> Option<&'b str> {
    match arg {
        Argument::BigIntLiteral(b) => Some(b.value.as_str()),
        _ => None,
    }
}
