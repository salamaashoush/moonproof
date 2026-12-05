//! What a lift takes from a function's emitted JS, read in source order:
//! the names of its locals, and its ledger operations with their VM-op
//! recipes. Everything else in a body comes from the typed program.
//!
//! - A binder is every declared local and every `fold`/`map` callback
//!   parameter the printer numbered (`name_N`); its unnumbered helper
//!   parameters (`e`, `t`) name nothing in the typed program.
//! - A ledger operation is a `__compactRuntime.queryLedgerState` call,
//!   possibly behind the `hasCoinCommitment` guard of a coin operation,
//!   and when it is a read, the `_descriptor_N.fromValue` decoding it names
//!   the type it reads.

use std::collections::VecDeque;

use moonproof_ir::ir::{Expression, SourceSpan};
use moonproof_ir::{RuntimeValue, VmInstr};
use oxc_ast::ast::{
    Argument, ArrayExpression, ArrowFunctionExpression, BindingPattern, CallExpression,
    ConditionalExpression, Expression as JsExpr, Statement as JsStmt, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use rustc_hash::FxHashMap;

use crate::adt_op;
use crate::ast_util as ast;
use crate::error::{LiftError, Result};
use crate::lift_ctx::LiftCtx;
use crate::vmops::lift_op_array_with_ctx;

/// What a ledger operation is matched by. Operations on one field keep
/// their order in both outputs; the operation's name comes from the
/// typed tree, since the JS spells only its VM ops.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) enum OpKey {
    Field(String),
    Kernel,
    Emit(u32, u32),
}

/// A call the JS makes, by what it calls.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) enum CallKey {
    /// `this._name_N(…)`: a circuit, witness or native, by its source name.
    Method(String),
    /// `__compactRuntime.crossContractCall(…)`.
    Contract,
}

/// One function's binders and ledger operations, in source order, and
/// where it, its calls and its `return` are in the Compact source.
#[derive(Default)]
pub(crate) struct Harvest {
    pub binders: Vec<String>,
    pub ops: FxHashMap<OpKey, VecDeque<Expression>>,
    pub calls: FxHashMap<CallKey, VecDeque<Option<SourceSpan>>>,
    pub decl_span: Option<SourceSpan>,
    pub return_span: Option<SourceSpan>,
}

/// Harvest a function body whose parameters are `params`.
pub(crate) fn harvest(
    params: Vec<String>,
    statements: &[JsStmt<'_>],
    ctx: &LiftCtx<'_>,
) -> Result<Harvest> {
    let mut walker = Walker {
        ctx,
        out: Harvest {
            binders: params,
            ops: FxHashMap::default(),
            calls: FxHashMap::default(),
            decl_span: None,
            return_span: None,
        },
        error: None,
    };
    for s in statements {
        walker.visit_statement(s);
    }
    walker.out.return_span = statements
        .iter()
        .rev()
        .find(|s| matches!(s, JsStmt::ReturnStatement(_)))
        .and_then(|s| ctx.locator?.span(s.span().start, s.span().end));
    match walker.error {
        Some(e) => Err(e),
        None => Ok(walker.out),
    }
}

/// `name_N`, the shape of every local the printer numbers.
fn is_numbered(name: &str) -> bool {
    name.rsplit_once('_').is_some_and(|(head, n)| {
        !head.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    })
}

fn pattern_names<'b>(p: &'b BindingPattern<'_>, out: &mut Vec<&'b str>) {
    match p {
        BindingPattern::BindingIdentifier(id) => out.push(id.name.as_str()),
        BindingPattern::ArrayPattern(arr) => {
            for el in arr.elements.iter().flatten() {
                pattern_names(el, out);
            }
        }
        BindingPattern::ObjectPattern(obj) => {
            for prop in &obj.properties {
                pattern_names(&prop.value, out);
            }
        }
        BindingPattern::AssignmentPattern(a) => pattern_names(&a.left, out),
    }
}

fn call_key(call: &CallExpression<'_>) -> Option<CallKey> {
    if let JsExpr::StaticMemberExpression(m) = ast::unparen(&call.callee)
        && matches!(ast::unparen(&m.object), JsExpr::ThisExpression(_))
    {
        let name = crate::contract::source_name(m.property.name.as_str());
        return Some(CallKey::Method(name.to_owned()));
    }
    (ast::member_chain(&call.callee).as_deref()
        == Some(&["__compactRuntime", "crossContractCall"][..]))
    .then_some(CallKey::Contract)
}

fn is_query_ledger(call: &CallExpression<'_>) -> bool {
    ast::member_chain(&call.callee).as_deref()
        == Some(&["__compactRuntime", "queryLedgerState"][..])
}

/// `queryLedgerState(…)` itself, or its `.value`.
fn as_query<'a, 'b>(e: &'b JsExpr<'a>) -> Option<&'b CallExpression<'a>> {
    let e = ast::unparen(e);
    if let Some(call) = ast::as_call(e) {
        return is_query_ledger(call).then_some(call);
    }
    let member = ast::as_static_member(e)?;
    (member.property.name.as_str() == "value")
        .then(|| ast::as_call(&member.object))
        .flatten()
        .filter(|c| is_query_ledger(c))
}

fn op_array<'a, 'b>(call: &'b CallExpression<'a>) -> Result<&'b ArrayExpression<'a>> {
    match call.arguments.get(2) {
        Some(Argument::ArrayExpression(arr)) => Ok(arr),
        _ => Err(LiftError::shape(
            "queryLedgerState",
            "third argument is not an op-array",
        )),
    }
}

/// An emit's op-array ends in its `log` op, which the printer writes as
/// the bare string `'log'`, an op without operands.
fn is_emit(arr: &ArrayExpression<'_>) -> bool {
    match arr
        .elements
        .last()
        .and_then(|el| el.as_expression())
        .map(ast::unparen)
    {
        Some(JsExpr::StringLiteral(op)) => op.value.as_str() == Some("log"),
        Some(e) => ast::as_object(e).is_some_and(|o| ast::prop(o, "log").is_some()),
        None => false,
    }
}

/// A ledger operation's operand: compactc binds every value it passes to
/// a local first, so an operand is a local or a constant.
fn operand(e: &JsExpr<'_>) -> Result<Expression> {
    let literal = |value| Ok(Expression::Literal { value });
    match ast::unparen(e) {
        JsExpr::Identifier(id) => Ok(Expression::Var {
            name: id.name.as_str().to_owned(),
        }),
        JsExpr::BooleanLiteral(b) => literal(RuntimeValue::Bool(b.value)),
        JsExpr::BigIntLiteral(b) => literal(match ast::bigint_to_i128(b.value.as_str()) {
            Some(i) => RuntimeValue::Int(i),
            None => RuntimeValue::String(b.value.as_str().to_owned()),
        }),
        other => Err(LiftError::shape(
            "ledger operand",
            format!("not a local or a constant: {other:?}"),
        )),
    }
}

struct Walker<'c, 'l> {
    ctx: &'c LiftCtx<'l>,
    out: Harvest,
    error: Option<LiftError>,
}

impl Walker<'_, '_> {
    fn fail(&mut self, e: LiftError) {
        self.error.get_or_insert(e);
    }

    fn push(&mut self, key: OpKey, e: Expression) {
        self.out.ops.entry(key).or_default().push_back(e);
    }

    fn lift_ops(&self, arr: &ArrayExpression<'_>, emit: bool) -> Result<Vec<VmInstr>> {
        if emit {
            let ctx = self.ctx.for_emit();
            lift_op_array_with_ctx(arr, self.ctx.descriptors, Some(&ctx), false)
        } else {
            lift_op_array_with_ctx(arr, self.ctx.descriptors, Some(self.ctx), false)
        }
    }

    /// Where the JS `node` came from in the Compact source.
    fn span_of(&self, node: oxc_span::Span) -> Option<Box<SourceSpan>> {
        self.ctx.locator?.span(node.start, node.end).map(Box::new)
    }

    /// A ledger query, decoded as `_descriptor_N` when `read_as` names it.
    fn query(&mut self, call: &CallExpression<'_>, read_as: Option<usize>) -> Result<()> {
        let arr = op_array(call)?;
        let emit = is_emit(arr);
        let vm_ops = self.lift_ops(arr, emit)?;
        if emit {
            let mut e = adt_op::reconstruct_emit(vm_ops)?;
            let Expression::Emit {
                event_version,
                event_tag,
                span,
                ..
            } = &mut e
            else {
                return Err(LiftError::shape("emit", "did not reconstruct to an emit"));
            };
            *span = self.span_of(call.span);
            let key = OpKey::Emit(*event_version, *event_tag);
            self.push(key, e);
            return Ok(());
        }
        let mut inv = adt_op::reconstruct(vm_ops, Vec::new(), self.ctx)?;
        inv.span = self.span_of(call.span);
        if inv.op_class == "read"
            && inv.adt != "Kernel"
            && let Some(ty) = read_as.and_then(|id| self.ctx.descriptors.get(id))
        {
            inv.result_type = ty.clone();
        }
        let key = if inv.adt == "Kernel" {
            OpKey::Kernel
        } else {
            OpKey::Field(inv.field.clone().unwrap_or_default())
        };
        self.push(key, Expression::AdtOp(inv));
        Ok(())
    }

    /// `hasCoinCommitment(context, coin, recipient) ? queryLedgerState(…) : throw`.
    fn coin_checked(&mut self, c: &ConditionalExpression<'_>) -> Result<bool> {
        let Some(test) = ast::as_call(ast::unparen(&c.test)) else {
            return Ok(false);
        };
        if ast::member_chain(&test.callee).as_deref()
            != Some(&["__compactRuntime", "hasCoinCommitment"][..])
        {
            return Ok(false);
        }
        let Some(query) = ast::as_call(ast::unparen(&c.consequent)).filter(|q| is_query_ledger(q))
        else {
            return Ok(false);
        };
        let nth = |i: usize| {
            test.arguments
                .get(i)
                .and_then(Argument::as_expression)
                .ok_or_else(|| LiftError::shape("hasCoinCommitment", "missing operand"))
        };
        let coin = operand(nth(1)?)?;
        let recipient = operand(nth(2)?)?;
        let vm_ops = self.lift_ops(op_array(query)?, false)?;
        let mut inv = adt_op::reconstruct_with_coin_check(vm_ops, coin, recipient, self.ctx)?;
        inv.span = self.span_of(query.span);
        self.push(
            OpKey::Field(inv.field.clone().unwrap_or_default()),
            Expression::AdtOp(inv),
        );
        Ok(true)
    }
}

impl<'a> Visit<'a> for Walker<'_, '_> {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let mut names = Vec::new();
        pattern_names(&it.id, &mut names);
        self.out.binders.extend(
            names
                .into_iter()
                .filter(|n| is_numbered(n))
                .map(str::to_owned),
        );
        if let Some(init) = &it.init {
            self.visit_expression(init);
        }
    }

    fn visit_arrow_function_expression(&mut self, it: &ArrowFunctionExpression<'a>) {
        let mut names = Vec::new();
        for p in &it.params.items {
            pattern_names(&p.pattern, &mut names);
        }
        self.out.binders.extend(
            names
                .into_iter()
                .filter(|n| is_numbered(n))
                .map(str::to_owned),
        );
        walk::walk_arrow_function_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Some(key) = call_key(it) {
            let span = self.span_of(it.span).map(|s| *s);
            self.out.calls.entry(key).or_default().push_back(span);
        }
        if is_query_ledger(it) {
            if let Err(e) = self.query(it, None) {
                self.fail(e);
            }
            return;
        }
        // `_descriptor_N.fromValue(<query>.value)` decodes a read as N.
        if let Some(chain) = ast::member_chain(&it.callee)
            && chain.len() == 2
            && chain[1] == "fromValue"
            && let Some(id) = ast::descriptor_id(chain[0])
            && let Some(query) = it
                .arguments
                .first()
                .and_then(Argument::as_expression)
                .and_then(as_query)
        {
            if let Err(e) = self.query(query, Some(id)) {
                self.fail(e);
            }
            return;
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_conditional_expression(&mut self, it: &ConditionalExpression<'a>) {
        match self.coin_checked(it) {
            Ok(true) => {}
            Ok(false) => walk::walk_conditional_expression(self, it),
            Err(e) => self.fail(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_names_are_the_printer_locals() {
        assert!(is_numbered("tmp_0"));
        assert!(is_numbered("bytes2_12"));
        assert!(is_numbered("__compact_pattern_tmp1_0"));
        assert!(!is_numbered("e"));
        assert!(!is_numbered("context"));
        assert!(!is_numbered("_0"));
    }
}
