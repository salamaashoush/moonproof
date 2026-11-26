//! Lift circuit-body JS expressions into IR [`Expression`]s.
//!
//! Coverage grows op-by-op against the differential corpus; every shape
//! not yet handled returns a precise [`LiftError`] rather than a wrong
//! lowering. Decode glue the IR does not model — `_descriptor_N.fromValue(x)`
//! and the trailing `.value` on a ledger read — is stripped.

use moonproof_runtime_ir::RuntimeValue;
use moonproof_runtime_ir::ir::{Expression, TupleItem, TypeDescriptor};
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, Expression as JsExpr, ObjectPropertyKind, UnaryOperator,
};

use crate::adt_op;
use crate::ast_util as ast;
use crate::error::{LiftError, Result};
use crate::lift_ctx::LiftCtx;
use crate::vmops::lift_op_array;

pub fn lift_expr(e: &JsExpr<'_>, ctx: &LiftCtx<'_>) -> Result<Expression> {
    match ast::unparen(e) {
        // Decode wrapper: `_descriptor_N.fromValue(inner)` → inner.
        JsExpr::CallExpression(_) | JsExpr::StaticMemberExpression(_) => {
            lift_call_or_member(e, ctx)
        }

        JsExpr::BooleanLiteral(b) => Ok(Expression::Literal {
            value: RuntimeValue::Bool(b.value),
        }),
        JsExpr::NumericLiteral(n) => ast::number_as(n.value)
            .map(|i| Expression::Literal {
                value: RuntimeValue::Int(i),
            })
            .ok_or_else(|| LiftError::shape("expr", "number is not an integer")),
        JsExpr::BigIntLiteral(b) => ast::bigint_to_i128(b.value.as_str())
            .map(|i| Expression::Literal {
                value: RuntimeValue::Int(i),
            })
            .ok_or_else(|| LiftError::shape("expr", "bigint out of range")),
        JsExpr::StringLiteral(s) => s
            .value
            .as_str()
            .map(|v| Expression::Literal {
                value: RuntimeValue::String(v.to_owned()),
            })
            .ok_or_else(|| LiftError::lone_surrogate("expr")),
        JsExpr::NullLiteral(_) => Ok(Expression::Literal {
            value: RuntimeValue::Null,
        }),

        // `!e` → not, except `!this._equal_N(a, b)` which is compactc's
        // `!=` lowering → `neq`.
        JsExpr::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
            if let Some(neq) = lift_not_equal(&u.argument, ctx)? {
                return Ok(neq);
            }
            Ok(Expression::Not {
                value: Box::new(lift_expr(&u.argument, ctx)?),
            })
        }

        // `a && b` / `a || b`.
        JsExpr::LogicalExpression(l) => {
            use oxc_ast::ast::LogicalOperator;
            let left = Box::new(lift_expr(&l.left, ctx)?);
            let right = Box::new(lift_expr(&l.right, ctx)?);
            match l.operator {
                LogicalOperator::And => Ok(Expression::And { left, right }),
                LogicalOperator::Or => Ok(Expression::Or { left, right }),
                LogicalOperator::Coalesce => Err(LiftError::shape("expr", "`??` has no IR form")),
            }
        }

        // `c ? a : b` → if-expression.
        JsExpr::ConditionalExpression(c) => Ok(Expression::If {
            cond: Box::new(lift_expr(&c.test, ctx)?),
            then: Box::new(lift_expr(&c.consequent, ctx)?),
            r#else: Box::new(lift_expr(&c.alternate, ctx)?),
        }),

        // `a == b` / `a < b` / `a + b` …
        JsExpr::BinaryExpression(b) => lift_binary(b, ctx),

        // `(e1, e2, …)` — compactc's comma-sequence lowering (e.g. the
        // temp-bind + bounds-check around a range-checked subtraction).
        JsExpr::SequenceExpression(seq) => Ok(Expression::Seq {
            items: seq
                .expressions
                .iter()
                .map(|e| lift_expr(e, ctx))
                .collect::<Result<_>>()?,
        }),

        // `t_0 = expr` — assignment to a local temp inside a comma seq.
        JsExpr::AssignmentExpression(a) => lift_assignment(a, ctx),

        // `[a, b, …]` → tuple/vector (single items).
        JsExpr::ArrayExpression(a) if a.elements.is_empty() => {
            Ok(Expression::Tuple { items: Vec::new() })
        }
        JsExpr::ArrayExpression(a) => {
            let items = a
                .elements
                .iter()
                .map(|el| lift_tuple_item(el, ctx))
                .collect::<Result<_>>()?;
            Ok(Expression::Tuple { items })
        }

        // `{ field: expr, … }` → struct construction. The IR `new` is
        // positional, so the field names are dropped — but first we use
        // them to recover the struct type (uniquely; ambiguous shapes
        // like `{bytes}` fall back to `Unknown` for the inference pass to
        // fill from the expected type).
        JsExpr::ObjectExpression(o) => {
            let mut field_names = Vec::with_capacity(o.properties.len());
            let mut arguments = Vec::with_capacity(o.properties.len());
            for p in &o.properties {
                let ObjectPropertyKind::ObjectProperty(op) = p else {
                    return Err(LiftError::shape("expr", "spread in struct literal"));
                };
                if let Some(name) = ast::key_name(&op.key) {
                    field_names.push(name);
                }
                arguments.push(lift_expr(&op.value, ctx)?);
            }
            let of_type = ctx
                .descriptors
                .struct_by_field_names(&field_names)
                .cloned()
                .unwrap_or(TypeDescriptor::Unknown);
            Ok(Expression::New { of_type, arguments })
        }

        // `new Uint8Array([b0, b1, …])` → a `Bytes<N>` literal.
        JsExpr::NewExpression(n) => lift_new(n, ctx),

        JsExpr::ComputedMemberExpression(m) => lift_constant_index(m, ctx),

        // A bare identifier is a circuit argument / local binding.
        JsExpr::Identifier(i) => Ok(Expression::Var {
            name: i.name.as_str().to_owned(),
        }),

        other => Err(LiftError::shape(
            "expr",
            format!("unsupported expression {other:?}"),
        )),
    }
}

/// `v[k]` with a constant `k` — compactc's `tuple-ref`, which also
/// indexes a vector at a constant position.
fn lift_constant_index(
    m: &oxc_ast::ast::ComputedMemberExpression<'_>,
    ctx: &LiftCtx<'_>,
) -> Result<Expression> {
    let index = match ast::unparen(&m.expression) {
        JsExpr::NumericLiteral(k) => numeric_u128(k),
        _ => None,
    }
    .ok_or_else(|| LiftError::shape("expr", "index is not a constant"))?;
    Ok(Expression::TupleRef {
        value: Box::new(lift_expr(&m.object, ctx)?),
        index: moonproof_runtime_ir::ir::IntLit::from_u128(index),
    })
}

/// A numeric literal's exact value as an unsigned integer, read from its
/// source text rather than its `f64` value.
fn numeric_u128(n: &oxc_ast::ast::NumericLiteral<'_>) -> Option<u128> {
    n.raw.as_ref()?.parse().ok()
}

/// `Array.from(bytes, BigInt)` is compactc's `bytes->vector`, and
/// `Uint8Array.from(vector, Number)` its `vector->bytes`
/// (print-typescript.ss). A vector literal's length is its item count;
/// any other operand's length is its type's, which the inference pass
/// fills in.
fn lift_bytes_vector(
    ctor: &str,
    call: &oxc_ast::ast::CallExpression<'_>,
    ctx: &LiftCtx<'_>,
) -> Result<Expression> {
    let what = format!("{ctor}.from");
    let element = if ctor == "Array" { "BigInt" } else { "Number" };
    if call.arguments.len() != 2
        || call.arguments.get(1).and_then(ast::arg_as_ident) != Some(element)
    {
        return Err(LiftError::shape(
            what,
            format!("expected `({{operand}}, {element})`"),
        ));
    }
    let operand = first_expr_arg(call)?;
    if ctor == "Array" {
        return Ok(Expression::BytesToVector {
            length: 0,
            value: Box::new(lift_expr(operand, ctx)?),
        });
    }
    // The operand of `vector->bytes` is a vector, so a literal one is the
    // compiler's `vector` node rather than the `tuple` an array literal
    // otherwise lifts to.
    match lift_expr(operand, ctx)? {
        Expression::Tuple { items } => Ok(Expression::VectorToBytes {
            length: u32::try_from(items.len())
                .map_err(|_| LiftError::shape(what, "vector literal too long"))?,
            value: Box::new(Expression::Vector { items }),
        }),
        value => Ok(Expression::VectorToBytes {
            length: 0,
            value: Box::new(value),
        }),
    }
}

/// An immediately-applied arrow, matched against the two shapes
/// print-typescript.ss emits:
///
/// * `((e, i) => e.slice(i, i+N))(x, Number(k))` — `bytes-slice` or
///   `vector-slice` of `x` from `k`, `N` long. The two print the same; the
///   inference pass picks by the operand's type.
/// * `((t1) => { if (t1 > Nn) { throw … } return t1; })(x)` —
///   `downcast-unsigned` of `x` to `Uint<0..N>`. The source bound is the
///   operand's type, left to the inference pass.
fn lift_applied_arrow(
    arrow: &oxc_ast::ast::ArrowFunctionExpression<'_>,
    call: &oxc_ast::ast::CallExpression<'_>,
    ctx: &LiftCtx<'_>,
) -> Result<Expression> {
    use moonproof_runtime_ir::ir::IntLit;
    use oxc_ast::ast::{BinaryOperator, Statement as JsStmt};

    let params: Vec<&str> = arrow
        .params
        .items
        .iter()
        .map(|p| match &p.pattern {
            oxc_ast::ast::BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
            _ => None,
        })
        .collect::<Option<_>>()
        .ok_or_else(|| LiftError::shape("arrow", "destructured parameter"))?;
    let is_param = |e: &JsExpr<'_>, i: usize| ast::as_ident(e) == params.get(i).copied();
    let args: Vec<&JsExpr<'_>> = call
        .arguments
        .iter()
        .map(|a| a.as_expression())
        .collect::<Option<_>>()
        .ok_or_else(|| LiftError::shape("arrow", "spread argument"))?;

    let statements = arrow
        .get_function_body()
        .map_or(&[][..], |b| b.statements.as_slice());
    match (
        params.len(),
        args.as_slice(),
        arrow.get_expression(),
        statements,
    ) {
        (2, [operand, start], Some(body), _) => {
            let slice = ast::as_call(body)
                .filter(|c| {
                    ast::as_static_member(&c.callee).is_some_and(|m| {
                        m.property.name.as_str() == "slice" && is_param(&m.object, 0)
                    })
                })
                .ok_or_else(|| LiftError::shape("arrow", "expression body is not `e.slice(…)`"))?;
            let length = match slice.arguments.as_slice() {
                [Argument::Identifier(from), Argument::BinaryExpression(end)]
                    if Some(from.name.as_str()) == params.get(1).copied()
                        && end.operator == BinaryOperator::Addition
                        && is_param(&end.left, 1) =>
                {
                    match ast::unparen(&end.right) {
                        JsExpr::NumericLiteral(n) => numeric_u128(n),
                        _ => None,
                    }
                    .ok_or_else(|| LiftError::shape("arrow", "slice length not constant"))?
                }
                _ => return Err(LiftError::shape("arrow", "slice bounds are not `(i, i+N)`")),
            };
            let start = match ast::as_call(start) {
                Some(n) if ast::as_ident(&n.callee) == Some("Number") && n.arguments.len() == 1 => {
                    first_expr_arg(n)?
                }
                _ => return Err(LiftError::shape("arrow", "slice start is not `Number(k)`")),
            };
            Ok(Expression::BytesSlice {
                value: Box::new(lift_expr(operand, ctx)?),
                start: Box::new(lift_expr(start, ctx)?),
                length: IntLit::from_u128(length),
                result_type: TypeDescriptor::Unknown,
            })
        }
        (1, [operand], None, [JsStmt::IfStatement(check), JsStmt::ReturnStatement(ret)])
            if check.alternate.is_none()
                && ret.argument.as_ref().is_some_and(|r| is_param(r, 0)) =>
        {
            let JsExpr::BinaryExpression(test) = ast::unparen(&check.test) else {
                return Err(LiftError::shape("arrow", "range check is not a comparison"));
            };
            let bound = match ast::unparen(&test.right) {
                JsExpr::BigIntLiteral(b)
                    if test.operator == BinaryOperator::GreaterThan && is_param(&test.left, 0) =>
                {
                    b.value.as_str()
                }
                _ => return Err(LiftError::shape("arrow", "range check is not `t > Nn`")),
            };
            let throws = match &check.consequent {
                JsStmt::BlockStatement(b) => {
                    matches!(b.body.as_slice(), [JsStmt::ThrowStatement(_)])
                }
                JsStmt::ThrowStatement(_) => true,
                _ => false,
            };
            if !throws {
                return Err(LiftError::shape("arrow", "range check does not throw"));
            }
            let bound: ethnum::I256 = bound
                .parse()
                .map_err(|_| LiftError::shape("arrow", "range bound not a valid integer"))?;
            Ok(Expression::DowncastUnsigned {
                from_bits: None,
                to_bits: IntLit(bound),
                value: Box::new(lift_expr(operand, ctx)?),
            })
        }
        _ => Err(LiftError::shape("arrow", "unsupported applied arrow")),
    }
}

/// `new Uint8Array([…])` is how compactc emits a `Bytes<N>` literal.
fn lift_new(n: &oxc_ast::ast::NewExpression<'_>, _ctx: &LiftCtx<'_>) -> Result<Expression> {
    if ast::as_ident(&n.callee) != Some("Uint8Array") {
        return Err(LiftError::shape(
            "expr",
            "unsupported `new` (only Uint8Array byte literals)",
        ));
    }
    let Some(Argument::ArrayExpression(arr)) = n.arguments.first() else {
        // `new Uint8Array(32)` (length form) is a zero-filled buffer.
        if let Some(len) = n.arguments.first().and_then(ast::arg_as_int) {
            let len = usize::try_from(len).unwrap_or(0);
            return Ok(Expression::Literal {
                value: RuntimeValue::Bytes(vec![0u8; len]),
            });
        }
        return Err(LiftError::shape("expr", "Uint8Array without a byte array"));
    };
    let mut bytes = Vec::with_capacity(arr.elements.len());
    for el in &arr.elements {
        match el {
            ArrayExpressionElement::NumericLiteral(b) => bytes.push(
                ast::number_as::<u8>(b.value)
                    .ok_or_else(|| LiftError::shape("expr", "Uint8Array element is not a byte"))?,
            ),
            other => {
                return Err(LiftError::shape(
                    "expr",
                    format!("non-byte in Uint8Array: {other:?}"),
                ));
            }
        }
    }
    Ok(Expression::Literal {
        value: RuntimeValue::Bytes(bytes),
    })
}

/// If `e` is `this._equal_N(a, b)`, lift it as `neq` (the `!` caller
/// already accounts for the negation). Returns `None` otherwise.
fn lift_not_equal(e: &JsExpr<'_>, ctx: &LiftCtx<'_>) -> Result<Option<Expression>> {
    let Some(call) = ast::as_call(ast::unparen(e)) else {
        return Ok(None);
    };
    let Some(name) = this_method_name(call) else {
        return Ok(None);
    };
    if circuit_source_name(name) != "equal" {
        return Ok(None);
    }
    let mut args = call.arguments.iter();
    let left = args
        .next()
        .ok_or_else(|| LiftError::shape("expr", "_equal missing lhs"))?;
    let right = args
        .next()
        .ok_or_else(|| LiftError::shape("expr", "_equal missing rhs"))?;
    Ok(Some(Expression::Neq {
        of_type: None,
        left: Box::new(lift_arg(left, ctx)?),
        right: Box::new(lift_arg(right, ctx)?),
    }))
}

fn lift_tuple_item(el: &ArrayExpressionElement<'_>, ctx: &LiftCtx<'_>) -> Result<TupleItem> {
    match el {
        ArrayExpressionElement::SpreadElement(_) | ArrayExpressionElement::Elision(_) => {
            Err(LiftError::shape("expr", "spread/elision in tuple literal"))
        }
        other => {
            let expr = other
                .as_expression()
                .ok_or_else(|| LiftError::shape("expr", "non-expression array element"))?;
            Ok(TupleItem {
                kind: "single".to_owned(),
                length: None,
                value: lift_expr(expr, ctx)?,
            })
        }
    }
}

/// `t_0 = expr` → `{expr:"assign", name, value}`. Only the plain `=`
/// operator to a bare identifier appears in compactc's emit.
fn lift_assignment(
    a: &oxc_ast::ast::AssignmentExpression<'_>,
    ctx: &LiftCtx<'_>,
) -> Result<Expression> {
    use oxc_ast::ast::{AssignmentOperator, AssignmentTarget};
    if a.operator != AssignmentOperator::Assign {
        return Err(LiftError::shape(
            "assign",
            format!("compound assignment {:?}", a.operator),
        ));
    }
    let AssignmentTarget::AssignmentTargetIdentifier(id) = &a.left else {
        return Err(LiftError::shape(
            "assign",
            "non-identifier assignment target",
        ));
    };
    Ok(Expression::Assign {
        name: id.name.as_str().to_owned(),
        value: Box::new(lift_expr(&a.right, ctx)?),
    })
}

fn lift_binary(b: &oxc_ast::ast::BinaryExpression<'_>, ctx: &LiftCtx<'_>) -> Result<Expression> {
    use oxc_ast::ast::BinaryOperator as Op;
    let left = Box::new(lift_expr(&b.left, ctx)?);
    let right = Box::new(lift_expr(&b.right, ctx)?);
    let op = |s: &str| Expression::Binop {
        op: s.to_owned(),
        bits: None,
        of_type: None,
        left: left.clone(),
        right: right.clone(),
    };
    match b.operator {
        Op::StrictEquality | Op::Equality => Ok(Expression::Eq {
            of_type: None,
            left,
            right,
        }),
        Op::StrictInequality | Op::Inequality => Ok(Expression::Neq {
            of_type: None,
            left,
            right,
        }),
        Op::LessThan => Ok(op("<")),
        Op::LessEqualThan => Ok(op("<=")),
        Op::GreaterThan => Ok(op(">")),
        Op::GreaterEqualThan => Ok(op(">=")),
        Op::Addition => Ok(op("+")),
        Op::Subtraction => Ok(op("-")),
        Op::Multiplication => Ok(op("*")),
        other => Err(LiftError::shape(
            "expr",
            format!("unsupported binary operator {other:?}"),
        )),
    }
}

fn lift_call_or_member(e: &JsExpr<'_>, ctx: &LiftCtx<'_>) -> Result<Expression> {
    if let Some(member) = ast::as_static_member(e) {
        let field = member.property.name.as_str();
        // `<ledger read>.value` — strip the decode projection.
        if field == "value"
            && let Some(call) = ast::as_call(&member.object)
            && is_query_ledger(call)
        {
            return lift_query_ledger(call, ctx);
        }
        // `expr.field` → struct element reference. The executor resolves
        // by field name, so the positional index is best-effort.
        return Ok(Expression::EltRef {
            value: Box::new(lift_expr(&member.object, ctx)?),
            field: field.to_owned(),
            index: moonproof_runtime_ir::ir::IntLit::ZERO,
        });
    }

    let call = ast::as_call(e).ok_or_else(|| LiftError::shape("expr", "not a call"))?;

    if let Some(chain) = ast::member_chain(&call.callee) {
        // `_descriptor_N.fromValue(inner)` → inner (decode glue).
        if chain.len() == 2 && ast::descriptor_id(chain[0]).is_some() && chain[1] == "fromValue" {
            return lift_expr(first_expr_arg(call)?, ctx);
        }
        if chain == ["__compactRuntime", "queryLedgerState"] {
            return lift_query_ledger(call, ctx);
        }
        if chain == ["__compactRuntime", "assert"] {
            return lift_assert(call, ctx);
        }
        if chain == ["__compactRuntime", "crossContractCall"] {
            return lift_cross_contract_call(call, ctx);
        }
        if chain.len() == 2
            && chain[0] == "__compactRuntime"
            && let Some(expr) = lift_runtime_call(chain[1], call, ctx)?
        {
            return Ok(expr);
        }
        if let [ctor @ ("Array" | "Uint8Array"), "from"] = chain.as_slice() {
            return lift_bytes_vector(ctor, call, ctx);
        }
    }

    // `((params) => body)(args)` — the immediately-applied arrows
    // print-typescript.ss emits for slices and narrowing casts.
    if let JsExpr::ArrowFunctionExpression(arrow) = ast::unparen(&call.callee) {
        return lift_applied_arrow(arrow, call, ctx);
    }

    // `this._method_0(...)` — circuit call, witness/native call, or the
    // `_equal_N` equality helper (compactc's `==` lowering).
    if let Some(name) = this_method_name(call) {
        // `this._folder_N(...)` / `this._mapper_N(...)` are compactc's
        // fold / map lowering.
        let src = circuit_source_name(name);
        if src == "folder" || src == "mapper" {
            return lift_fold_or_map(name, src == "folder", call, ctx);
        }
        if circuit_source_name(name) == "equal" {
            // `this._equal_N(a, b)` ⇐ `a == b`.
            let mut args = call.arguments.iter();
            let left = args
                .next()
                .ok_or_else(|| LiftError::shape("expr", "_equal missing lhs"))?;
            let right = args
                .next()
                .ok_or_else(|| LiftError::shape("expr", "_equal missing rhs"))?;
            return Ok(Expression::Eq {
                of_type: None,
                left: Box::new(lift_arg(left, ctx)?),
                right: Box::new(lift_arg(right, ctx)?),
            });
        }
        // Circuit / witness calls thread `context, partialProofData`;
        // pure circuits do not. Drop them when present.
        let skip = if call_threads_context(call) { 2 } else { 0 };
        let arguments = call
            .arguments
            .iter()
            .skip(skip)
            .map(|a| lift_arg(a, ctx))
            .collect::<Result<_>>()?;
        return Ok(Expression::Call {
            function: circuit_source_name(name).to_owned(),
            function_uniq: ctx
                .natives
                .get(name)
                .or_else(|| ctx.circuits.get(name))
                .copied(),
            arguments,
        });
    }

    Err(LiftError::shape("expr", "unsupported call shape"))
}

/// `__compactRuntime.<fn>(...)` runtime helpers that lower to a typed IR
/// node. Returns `None` for names handled elsewhere (assert,
/// queryLedgerState) so the caller can continue.
/// A string-literal argument, if that position holds one.
fn str_arg(call: &oxc_ast::ast::CallExpression<'_>, i: usize) -> Result<Option<String>> {
    match call.arguments.get(i) {
        Some(Argument::StringLiteral(s)) => s
            .value
            .as_str()
            .map(|v| Some(v.to_owned()))
            .ok_or_else(|| LiftError::lone_surrogate("call argument")),
        _ => Ok(None),
    }
}

/// Resolve the target of a bytes-to-number cast from the type name
/// compactc passes for its range-error message. Anything that is not one
/// of the field names is a `Uint` bounded by the `maxval` argument.
fn type_from_cast_name(
    name: &str,
    maxval: Option<u32>,
) -> moonproof_runtime_ir::ir::TypeDescriptor {
    use moonproof_runtime_ir::ir::{IntLit, TypeDescriptor};
    match name {
        "Field" => TypeDescriptor::Field,
        "JubjubScalar" => TypeDescriptor::JubjubScalar,
        "Secp256k1Base" => TypeDescriptor::Secp256k1Base,
        "Secp256k1Scalar" => TypeDescriptor::Secp256k1Scalar,
        "Secp256r1Base" => TypeDescriptor::Secp256r1Base,
        "Secp256r1Scalar" => TypeDescriptor::Secp256r1Scalar,
        "Curve25519Base" => TypeDescriptor::Curve25519Base,
        "Curve25519Scalar" => TypeDescriptor::Curve25519Scalar,
        // The bound is a bigint the `int_arg` helper only reads when it
        // fits `u32`; wider bounds fall to the inference pass, as before.
        _ => maxval.map_or(TypeDescriptor::Unknown, |m| TypeDescriptor::Uint {
            maxval: IntLit::from_u128(u128::from(m)),
            alignment_bytes: None,
        }),
    }
}

fn lift_runtime_call(
    fname: &str,
    call: &oxc_ast::ast::CallExpression<'_>,
    ctx: &LiftCtx<'_>,
) -> Result<Option<Expression>> {
    use moonproof_runtime_ir::ir::TypeDescriptor;
    let nth = |i: usize| -> Result<&JsExpr<'_>> {
        call.arguments
            .get(i)
            .and_then(|a| a.as_expression())
            .ok_or_else(|| {
                LiftError::shape(format!("__compactRuntime.{fname}"), "missing argument")
            })
    };
    let int_arg = |i: usize| -> Result<u32> {
        match call.arguments.get(i) {
            Some(Argument::NumericLiteral(n)) => ast::number_as(n.value)
                .ok_or_else(|| LiftError::shape(fname, "length out of range")),
            Some(Argument::BigIntLiteral(b)) => ast::bigint_to_i128(b.value.as_str())
                .and_then(|v| u32::try_from(v).ok())
                .ok_or_else(|| LiftError::shape(fname, "length out of range")),
            _ => Err(LiftError::shape(fname, "expected integer length")),
        }
    };
    let expr = match fname {
        // `convertFieldToBytes(len, value, loc)`, renamed to
        // `convertBigintToBytes` in 0.33 when it was generalized to
        // cover `Uint` as well as `Field`. Both names accepted so JS
        // emitted by either toolchain still lifts.
        "convertFieldToBytes" | "convertBigintToBytes" => Expression::FieldToBytes {
            length: int_arg(0)?,
            // The JS emit does not name the source field; the fork's IR
            // does. Left for the inference pass to fill in.
            field_type: None,
            value: Box::new(lift_expr(nth(1)?, ctx)?),
        },
        // `convertBytesToField` / `convertBytesToUint`.
        //
        // 0.33 gave both the same five-parameter shape
        // `(maxval, n, bytes, typeName, src)`, where `typeName` is the
        // target type spelled for the range-error message — so the
        // target no longer has to be inferred, it is stated. Before
        // that, `convertBytesToField` was `(n, bytes, src)` and
        // `convertBytesToUint` was `(maxval, n, bytes, src)`; dispatch
        // on arity so JS from either toolchain lifts.
        "convertBytesToField" | "convertBytesToUint" => {
            let named_shape = call.arguments.len() >= 5;
            let (len_at, value_at) = if named_shape || fname == "convertBytesToUint" {
                (1, 2)
            } else {
                (0, 1)
            };
            let to = match str_arg(call, 3)?.filter(|_| named_shape) {
                Some(name) => type_from_cast_name(&name, int_arg(0).ok()),
                // Pre-0.33: the callee name is the only signal, and a
                // `Uint` target's bound is left to the inference pass.
                None if fname == "convertBytesToField" => TypeDescriptor::Field,
                None => TypeDescriptor::Unknown,
            };
            Expression::CastFromBytes {
                to,
                length: int_arg(len_at)?,
                value: Box::new(lift_expr(nth(value_at)?, ctx)?),
            }
        }
        // `x as JubjubScalar`. compactc 0.36 emits the cast explicitly
        // and reduces the operand modulo the scalar field; earlier
        // toolchains erased it, which `infer::backfill_alias_casts`
        // recovers. The operand's type is left to the inference pass.
        "convertNumericToJubjubScalar" => Expression::CastToField {
            field_type: moonproof_runtime_ir::ir::FieldType::JubjubScalar,
            from: TypeDescriptor::Unknown,
            value: Box::new(lift_expr(nth(0)?, ctx)?),
        },
        // Field arithmetic (non-range-provable). print-typescript.ss
        // lowers `+`, `-` and `*` to a per-field function, so the
        // callee name carries both the operator and the operand type;
        // the runtime-ir fork emits the same pair as a typed `Binop`.
        "addField"
        | "subField"
        | "mulField"
        | "secp256k1BaseAdd"
        | "secp256k1BaseSub"
        | "secp256k1BaseMul"
        | "secp256k1ScalarAdd"
        | "secp256k1ScalarSub"
        | "secp256k1ScalarMul"
        | "secp256r1BaseAdd"
        | "secp256r1BaseSub"
        | "secp256r1BaseMul"
        | "secp256r1ScalarAdd"
        | "secp256r1ScalarSub"
        | "secp256r1ScalarMul"
        | "curve25519BaseAdd"
        | "curve25519BaseSub"
        | "curve25519BaseMul"
        | "curve25519ScalarAdd"
        | "curve25519ScalarSub"
        | "curve25519ScalarMul" => {
            // `addField` names its operator first, the curve helpers last.
            let op = if fname.starts_with("add") || fname.ends_with("Add") {
                "+"
            } else if fname.starts_with("sub") || fname.ends_with("Sub") {
                "-"
            } else {
                "*"
            };
            let of_type = [
                ("secp256k1Base", TypeDescriptor::Secp256k1Base),
                ("secp256k1Scalar", TypeDescriptor::Secp256k1Scalar),
                ("secp256r1Base", TypeDescriptor::Secp256r1Base),
                ("secp256r1Scalar", TypeDescriptor::Secp256r1Scalar),
                ("curve25519Base", TypeDescriptor::Curve25519Base),
                ("curve25519Scalar", TypeDescriptor::Curve25519Scalar),
            ]
            .into_iter()
            .find_map(|(prefix, ty)| fname.starts_with(prefix).then_some(ty))
            .unwrap_or(TypeDescriptor::Field);
            Expression::Binop {
                op: op.to_owned(),
                bits: None,
                of_type: Some(of_type),
                left: Box::new(lift_expr(nth(0)?, ctx)?),
                right: Box::new(lift_expr(nth(1)?, ctx)?),
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(expr))
}

/// Whether a `this._x(...)` call threads `(context, partialProofData)` as
/// its first two arguments (impure circuit / witness call) vs a pure
/// circuit call.
fn call_threads_context(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    matches!(call.arguments.first(), Some(Argument::Identifier(i)) if i.name.as_str() == "context")
}

/// Lift `this._folder_N(f, init, …args)` → `fold`, or
/// `this._mapper_N(f, …args)` → `map`. The fold/map function is a
/// reference to the per-element circuit; the length is the helper's loop
/// bound (recovered from [`crate::lift_ctx::LiftCtx::folders`]); element
/// types are filled by the inference pass.
fn lift_fold_or_map(
    method: &str,
    is_fold: bool,
    call: &oxc_ast::ast::CallExpression<'_>,
    ctx: &LiftCtx<'_>,
) -> Result<Expression> {
    use moonproof_runtime_ir::ir::{IntLit, TypeDescriptor};

    let length = *ctx.folders.get(method).ok_or_else(|| {
        LiftError::shape(
            "fold/map",
            format!("no recorded loop length for `{method}`"),
        )
    })?;

    let f = call
        .arguments
        .first()
        .ok_or_else(|| LiftError::shape("fold/map", "missing function"))?;
    let function = lift_function_ref(f)?;

    // map-arg value, with its element + cast types left for inference.
    let map_arg = |e: &JsExpr<'_>, ctx: &LiftCtx<'_>| -> Result<RuntimeValue> {
        let value = expr_to_value(&lift_expr(e, ctx)?);
        Ok(obj([
            ("value", value),
            ("type", descriptor_value(&TypeDescriptor::Unknown)),
            ("cast-to", descriptor_value(&TypeDescriptor::Unknown)),
        ]))
    };

    if is_fold {
        // (f, initial, …collection-args)
        let init = arg_node(call.arguments.get(1))?;
        let initial = obj([
            ("value", expr_to_value(&lift_expr(init, ctx)?)),
            ("type", descriptor_value(&TypeDescriptor::Unknown)),
        ]);
        let arguments = call
            .arguments
            .iter()
            .skip(2)
            .map(|a| map_arg(arg_node(Some(a))?, ctx))
            .collect::<Result<_>>()?;
        Ok(Expression::Fold {
            length: IntLit::from_u128(u128::from(length)),
            function,
            initial,
            arguments,
        })
    } else {
        // (f, …collection-args)
        let arguments = call
            .arguments
            .iter()
            .skip(1)
            .map(|a| map_arg(arg_node(Some(a))?, ctx))
            .collect::<Result<_>>()?;
        Ok(Expression::Map {
            length: IntLit::from_u128(u128::from(length)),
            function,
            arguments,
        })
    }
}

/// `(…args) => this._circuit_N(…args)` → `{kind:"fref", name:"circuit"}`.
fn lift_function_ref(arg: &Argument<'_>) -> Result<RuntimeValue> {
    let JsExpr::ArrowFunctionExpression(arrow) = arg_node(Some(arg))? else {
        return Err(LiftError::shape("fold/map", "function is not an arrow"));
    };
    // Find the `this._circuit_N(...)` call inside the arrow body.
    let circuit = |call| this_method_name(call).map(circuit_source_name);
    let name = match arrow.get_function_body() {
        Some(body) => body.statements.iter().find_map(|s| {
            let call = match s {
                oxc_ast::ast::Statement::ExpressionStatement(es) => ast::as_call(&es.expression),
                oxc_ast::ast::Statement::ReturnStatement(r) => {
                    r.argument.as_ref().and_then(ast::as_call)
                }
                _ => None,
            }?;
            circuit(call)
        }),
        None => arrow
            .get_expression()
            .and_then(ast::as_call)
            .and_then(circuit),
    };
    let name =
        name.ok_or_else(|| LiftError::shape("fold/map", "arrow body has no circuit call"))?;
    Ok(obj([
        ("kind", RuntimeValue::String("fref".to_owned())),
        ("name", RuntimeValue::String(name.to_owned())),
    ]))
}

fn arg_node<'a, 'b>(arg: Option<&'b Argument<'a>>) -> Result<&'b JsExpr<'a>> {
    arg.and_then(|a| a.as_expression())
        .ok_or_else(|| LiftError::shape("fold/map", "missing/spread argument"))
}

fn obj<const N: usize>(fields: [(&str, RuntimeValue); N]) -> RuntimeValue {
    RuntimeValue::Object(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn expr_to_value(e: &Expression) -> RuntimeValue {
    serde_json::to_value(e).map_or(RuntimeValue::Null, RuntimeValue::from)
}

fn descriptor_value(d: &moonproof_runtime_ir::ir::TypeDescriptor) -> RuntimeValue {
    serde_json::to_value(d).map_or(RuntimeValue::Null, RuntimeValue::from)
}

fn lift_query_ledger(
    call: &oxc_ast::ast::CallExpression<'_>,
    ctx: &LiftCtx<'_>,
) -> Result<Expression> {
    let arr = call
        .arguments
        .get(2)
        .and_then(|a| match a {
            Argument::ArrayExpression(arr) => Some(arr.as_ref()),
            _ => None,
        })
        .ok_or_else(|| LiftError::shape("queryLedgerState", "3rd arg is not an op-array"))?;
    let vm_ops = lift_op_array(arr, ctx.descriptors, false)?;
    let inv = adt_op::reconstruct(vm_ops, Vec::new(), ctx)?;
    Ok(Expression::AdtOp(inv))
}

/// `crossContractCall({ interfaceName, calleeCircuitId, calleeAddress:
/// decodeContractAddress((<address>).bytes), args: [...], ... })`, the
/// lowering print-typescript.ss gives a `contract-call`.
fn lift_cross_contract_call(
    call: &oxc_ast::ast::CallExpression<'_>,
    ctx: &LiftCtx<'_>,
) -> Result<Expression> {
    const WHAT: &str = "crossContractCall";
    let options = ast::as_object(first_expr_arg(call)?)
        .ok_or_else(|| LiftError::shape(WHAT, "argument is not an options object"))?;
    let field = |name: &str| -> Result<&JsExpr<'_>> {
        options
            .properties
            .iter()
            .find_map(|p| match p {
                ObjectPropertyKind::ObjectProperty(op) if ast::key_name(&op.key) == Some(name) => {
                    Some(&op.value)
                }
                _ => None,
            })
            .ok_or_else(|| LiftError::shape(WHAT, format!("no `{name}`")))
    };
    let string = |name: &str| -> Result<String> {
        match ast::unparen(field(name)?) {
            JsExpr::StringLiteral(s) => s
                .value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| LiftError::lone_surrogate(WHAT)),
            _ => Err(LiftError::shape(WHAT, format!("`{name}` is not a string"))),
        }
    };
    let interface = string("interfaceName")?;
    let address_type = ctx
        .contract_types
        .iter()
        .find(|t| matches!(t, TypeDescriptor::Contract { name, .. } if *name == interface))
        .cloned()
        .ok_or_else(|| {
            LiftError::shape(WHAT, format!("contract type '{interface}' is not declared"))
        })?;
    let decode = ast::as_call(field("calleeAddress")?)
        .filter(|c| {
            ast::member_chain(&c.callee).as_deref()
                == Some(&["__compactRuntime", "decodeContractAddress"][..])
        })
        .ok_or_else(|| LiftError::shape(WHAT, "`calleeAddress` is not decodeContractAddress"))?;
    let bytes = ast::as_static_member(first_expr_arg(decode)?)
        .filter(|m| m.property.name.as_str() == "bytes")
        .ok_or_else(|| LiftError::shape(WHAT, "decodeContractAddress of other than `.bytes`"))?;
    let JsExpr::ArrayExpression(args) = ast::unparen(field("args")?) else {
        return Err(LiftError::shape(WHAT, "`args` is not an array"));
    };
    let arguments = args
        .elements
        .iter()
        .map(|el| {
            el.as_expression()
                .ok_or_else(|| LiftError::shape(WHAT, "spread in `args`"))
                .and_then(|e| lift_expr(e, ctx))
        })
        .collect::<Result<_>>()?;
    Ok(Expression::ContractCall {
        circuit: string("calleeCircuitId")?,
        address: Box::new(lift_expr(&bytes.object, ctx)?),
        address_type,
        arguments,
    })
}

fn lift_assert(call: &oxc_ast::ast::CallExpression<'_>, ctx: &LiftCtx<'_>) -> Result<Expression> {
    let cond = first_expr_arg(call)?;
    let message = match call.arguments.get(1) {
        Some(Argument::StringLiteral(s)) => s
            .value
            .as_str()
            .ok_or_else(|| LiftError::lone_surrogate("assert"))?
            .to_owned(),
        _ => String::new(),
    };
    Ok(Expression::Assert {
        cond: Box::new(lift_expr(cond, ctx)?),
        message,
    })
}

fn is_query_ledger(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    ast::member_chain(&call.callee).as_deref()
        == Some(&["__compactRuntime", "queryLedgerState"][..])
}

/// If the call is `this._method_0(...)`, returns `_method_0`.
fn this_method_name<'b>(call: &'b oxc_ast::ast::CallExpression<'_>) -> Option<&'b str> {
    let member = ast::as_static_member(&call.callee)?;
    matches!(ast::unparen(&member.object), JsExpr::ThisExpression(_))
        .then(|| member.property.name.as_str())
}

/// `_assertNotPaused_0` → `assertNotPaused` (strip the leading `_` and a
/// trailing `_<digits>` disambiguator).
fn circuit_source_name(method: &str) -> &str {
    let stripped = method.strip_prefix('_').unwrap_or(method);
    match stripped.rsplit_once('_') {
        Some((head, suf)) if !suf.is_empty() && suf.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => stripped,
    }
}

fn first_expr_arg<'a, 'b>(call: &'b oxc_ast::ast::CallExpression<'a>) -> Result<&'b JsExpr<'a>> {
    match call.arguments.first() {
        Some(Argument::SpreadElement(_)) | None => {
            Err(LiftError::shape("expr", "call has no positional argument"))
        }
        Some(arg) => arg_expr(arg),
    }
}

/// Borrow an `Argument` as an `Expression`. Spreads are rejected.
fn arg_expr<'a, 'b>(arg: &'b Argument<'a>) -> Result<&'b JsExpr<'a>> {
    // Each `Argument` expression variant maps to the same `Expression`
    // variant; rather than reconstruct, lift the variant directly.
    lift_arg_node(arg)
}

fn lift_arg(arg: &Argument<'_>, ctx: &LiftCtx<'_>) -> Result<Expression> {
    lift_expr(lift_arg_node(arg)?, ctx)
}

/// Returns the inner `Expression` of an `Argument`, rejecting spreads.
/// `Argument` shares `Expression`'s variants, so this is a thin re-match.
fn lift_arg_node<'a, 'b>(arg: &'b Argument<'a>) -> Result<&'b JsExpr<'a>> {
    match arg {
        Argument::SpreadElement(_) => Err(LiftError::shape("expr", "spread argument")),
        // Inherited Expression variants — borrow through to the matching
        // `Expression`. Because the layouts are identical OXC lets us
        // match the `Argument` as an `Expression` via `as_expression`.
        _ => arg
            .as_expression()
            .ok_or_else(|| LiftError::shape("expr", "non-expression argument")),
    }
}
