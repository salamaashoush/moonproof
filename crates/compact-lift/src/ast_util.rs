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

/// Stack-allocated dotted identifier chain (up to 4 segments, covering every
/// chain compactc emits: `__compactRuntime.StateValue.newCell`, `_descriptor_N.toValue`,
/// etc.) — avoids a `Vec` heap allocation on every call/member expression.
pub struct MemberChain<'a> {
    parts: [&'a str; 4],
    len: usize,
}

impl<'a> MemberChain<'a> {
    #[inline]
    pub fn as_slice(&self) -> &[&'a str] {
        &self.parts[..self.len]
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn first(&self) -> Option<&&'a str> {
        self.as_slice().first()
    }

    #[inline]
    pub fn last(&self) -> Option<&&'a str> {
        self.as_slice().last()
    }

    pub fn join(&self, sep: &str) -> String {
        self.as_slice().join(sep)
    }
}

impl<'a> std::ops::Deref for MemberChain<'a> {
    type Target = [&'a str];
    #[inline]
    fn deref(&self) -> &[&'a str] {
        self.as_slice()
    }
}

impl<const N: usize> PartialEq<[&str; N]> for MemberChain<'_> {
    #[inline]
    fn eq(&self, other: &[&str; N]) -> bool {
        self.as_slice() == other.as_slice()
    }
}

/// The dotted identifier chain of a static-member / identifier
/// expression, e.g. `__compactRuntime.StateValue.newCell` →
/// `["__compactRuntime", "StateValue", "newCell"]`. `None` if any link
/// is not a plain identifier / static-member (or exceeds 4 segments).
pub fn member_chain<'b>(e: &'b Expression<'_>) -> Option<MemberChain<'b>> {
    fn walk<'b>(e: &'b Expression<'_>, parts: &mut [&'b str; 4], len: &mut usize) -> bool {
        match unparen(e) {
            Expression::Identifier(i) => {
                if *len >= 4 {
                    return false;
                }
                parts[*len] = i.name.as_str();
                *len += 1;
                true
            }
            Expression::StaticMemberExpression(m) => {
                if !walk(&m.object, parts, len) || *len >= 4 {
                    return false;
                }
                parts[*len] = m.property.name.as_str();
                *len += 1;
                true
            }
            _ => false,
        }
    }
    let mut parts = [""; 4];
    let mut len = 0;
    if walk(e, &mut parts, &mut len) {
        Some(MemberChain { parts, len })
    } else {
        None
    }
}

/// Zero-allocation check that `obj` has exactly the one own property `k1`.
#[inline]
pub fn has_exact_keys_1(obj: &ObjectExpression<'_>, k1: &str) -> bool {
    if obj.properties.len() != 1 {
        return false;
    }
    matches!(
        &obj.properties[0],
        oxc_ast::ast::ObjectPropertyKind::ObjectProperty(op) if key_name(&op.key) == Some(k1)
    )
}

/// Zero-allocation check that `obj` has exactly the two own properties `k1`
/// and `k2` (in either order).
#[inline]
pub fn has_exact_keys_2(obj: &ObjectExpression<'_>, k1: &str, k2: &str) -> bool {
    if obj.properties.len() != 2 {
        return false;
    }
    let (
        oxc_ast::ast::ObjectPropertyKind::ObjectProperty(p0),
        oxc_ast::ast::ObjectPropertyKind::ObjectProperty(p1),
    ) = (&obj.properties[0], &obj.properties[1])
    else {
        return false;
    };
    let (Some(a), Some(b)) = (key_name(&p0.key), key_name(&p1.key)) else {
        return false;
    };
    (a == k1 && b == k2) || (a == k2 && b == k1)
}

/// Zero-allocation check that `obj` has exactly the three own properties
/// `k1`, `k2`, `k3` (in any order).
#[inline]
pub fn has_exact_keys_3(obj: &ObjectExpression<'_>, k1: &str, k2: &str, k3: &str) -> bool {
    if obj.properties.len() != 3 {
        return false;
    }
    let mut seen = [false; 3];
    for p in &obj.properties {
        let oxc_ast::ast::ObjectPropertyKind::ObjectProperty(op) = p else {
            return false;
        };
        match key_name(&op.key) {
            Some(k) if k == k1 => seen[0] = true,
            Some(k) if k == k2 => seen[1] = true,
            Some(k) if k == k3 => seen[2] = true,
            _ => return false,
        }
    }
    seen == [true, true, true]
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
