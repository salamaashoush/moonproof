//! Lift a circuit/constructor method body into the IR [`Statement`]
//! tree.

use moonproof_ir::ir::{BindingTarget, Expression, Statement, TypeDescriptor};
use oxc_ast::ast::{BindingPattern, FunctionBody, Statement as JsStmt, VariableDeclaration};

use crate::error::{LiftError, Result};
use crate::expr::lift_expr;
use crate::lift_ctx::LiftCtx;

/// Lift a method body. A single mapped statement stays unwrapped (the IR
/// emits `{stmt:"expr"}` for a one-line body); multiple become a `seq`.
pub fn lift_body(body: &FunctionBody<'_>, ctx: &LiftCtx<'_>) -> Result<Statement> {
    lift_statements(&body.statements, ctx)
}

pub fn lift_statements(stmts: &[JsStmt<'_>], ctx: &LiftCtx<'_>) -> Result<Statement> {
    let mut items = Vec::new();
    for s in stmts {
        if let Some(stmt) = lift_stmt(s, ctx)? {
            items.push(stmt);
        }
    }
    Ok(match items.len() {
        0 => Statement::Noop,
        1 => items.pop().unwrap(),
        _ => Statement::Seq { items },
    })
}

fn lift_stmt(s: &JsStmt<'_>, ctx: &LiftCtx<'_>) -> Result<Option<Statement>> {
    match s {
        JsStmt::ReturnStatement(r) => {
            let value = match r.argument.as_ref() {
                None => Expression::Tuple { items: Vec::new() },
                Some(e) => lift_expr(e, ctx)?,
            };
            Ok(Some(Statement::Expr { value }))
        }
        JsStmt::ExpressionStatement(es) => Ok(Some(Statement::Expr {
            value: lift_expr(&es.expression, ctx)?,
        })),
        JsStmt::IfStatement(if_stmt) => {
            let cond = lift_expr(&if_stmt.test, ctx)?;
            let then = Box::new(lift_block(&if_stmt.consequent, ctx)?);
            let r#else = match if_stmt.alternate.as_ref() {
                Some(alt) => Some(Box::new(lift_block(alt, ctx)?)),
                None => None,
            };
            Ok(Some(Statement::If { cond, then, r#else }))
        }
        JsStmt::BlockStatement(b) => Ok(Some(lift_statements(&b.body, ctx)?)),
        JsStmt::VariableDeclaration(decl) => lift_const(decl, ctx).map(Some),
        // Validation glue compactc emits in public wrappers (throw, the
        // typeError guards). Real circuit bodies don't contain these; if
        // one is reached the classifier mislabeled a method.
        other => Err(LiftError::shape(
            "stmt",
            format!("unsupported statement {other:?}"),
        )),
    }
}

fn lift_block(s: &JsStmt<'_>, ctx: &LiftCtx<'_>) -> Result<Statement> {
    match s {
        JsStmt::BlockStatement(b) => lift_statements(&b.body, ctx),
        single => lift_stmt(single, ctx).map(|o| o.unwrap_or(Statement::Noop)),
    }
}

/// `const x = e` → const binding; `const [a, b] = e` → destructure. The
/// binding type is erased in the JS and recovered by a later
/// type-inference pass, so it is `Unknown` here.
fn lift_const(decl: &VariableDeclaration<'_>, ctx: &LiftCtx<'_>) -> Result<Statement> {
    match decl.declarations.as_slice() {
        [] => Err(LiftError::shape("const", "empty declaration")),
        [d] => lift_declarator(d, ctx),
        // `let tmp_0, z_0;` declares every temp a comma-sequence assigns.
        many => Ok(Statement::Seq {
            items: many
                .iter()
                .map(|d| lift_declarator(d, ctx))
                .collect::<Result<_>>()?,
        }),
    }
}

fn lift_declarator(
    d: &oxc_ast::ast::VariableDeclarator<'_>,
    ctx: &LiftCtx<'_>,
) -> Result<Statement> {
    match &d.id {
        BindingPattern::BindingIdentifier(id) => {
            // An uninitialized `let t;` (a temp the compiler assigns into
            // later via a comma-sequence) lowers to a value-less
            // single-binding destructure.
            let Some(value) = d.init.as_ref() else {
                return Ok(Statement::ConstDestructure {
                    bindings: vec![BindingTarget {
                        name: id.name.as_str().to_owned(),
                        binding_type: TypeDescriptor::Unknown,
                    }],
                });
            };
            Ok(Statement::Const {
                binding: BindingTarget {
                    name: id.name.as_str().to_owned(),
                    binding_type: TypeDescriptor::Unknown,
                },
                value: lift_expr(value, ctx)?,
            })
        }
        BindingPattern::ArrayPattern(arr) => {
            let bindings = arr
                .elements
                .iter()
                .flatten()
                .map(|el| match el {
                    BindingPattern::BindingIdentifier(id) => Ok(BindingTarget {
                        name: id.name.as_str().to_owned(),
                        binding_type: TypeDescriptor::Unknown,
                    }),
                    _ => Err(LiftError::shape("const", "nested destructure pattern")),
                })
                .collect::<Result<_>>()?;
            Ok(Statement::ConstDestructure { bindings })
        }
        other => Err(LiftError::shape(
            "const",
            format!("unsupported binding pattern {other:?}"),
        )),
    }
}
