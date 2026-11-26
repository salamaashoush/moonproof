//! Locate circuit methods on the `Contract` class and collect the
//! `queryLedgerState` op-arrays inside a method body.
//!
//! The full circuit-body lift (statements, expressions, witnesses) is
//! built on top of this.

use std::marker::PhantomData;

use moonproof_runtime_ir::VmInstr;
use oxc_ast::ast::{
    Argument, CallExpression, Class, ClassElement, Declaration, Function, Program, Statement,
};
use oxc_ast_visit::Visit;
use oxc_ast_visit::walk::walk_call_expression;

use crate::ast_util as ast;
use crate::descriptors::Descriptors;
use crate::error::Result;
use crate::vmops::lift_op_array;

fn class_named(class: &Class<'_>, name: &str) -> bool {
    class.id.as_ref().map(|id| id.name.as_str()) == Some(name)
}

/// The exported `class Contract { … }`.
pub fn find_contract_class<'a, 'p>(program: &'p Program<'a>) -> Option<&'p Class<'a>> {
    for stmt in &program.body {
        match stmt {
            Statement::ClassDeclaration(c) if class_named(c, "Contract") => return Some(c),
            Statement::ExportDeclaration(e) => {
                if let Declaration::ClassDeclaration(c) = &e.declaration
                    && class_named(c, "Contract")
                {
                    return Some(c);
                }
            }
            _ => {}
        }
    }
    None
}

/// Map each `_folder_N` / `_mapper_N` helper method to its loop bound
/// (`for (let i = 0; i < N; …)`), the length of the fold/map. compactc
/// erases this length from the call site, keeping it only in the helper.
pub fn folder_lengths(class: &Class<'_>) -> std::collections::HashMap<String, u32> {
    use oxc_ast::ast::{Expression as JsExpr, Statement as JsStmt};
    let mut out = std::collections::HashMap::new();
    for el in &class.body.body {
        let ClassElement::MethodDefinition(m) = el else {
            continue;
        };
        let Some(name) = ast::key_name(&m.key) else {
            continue;
        };
        let src = name.strip_prefix('_').unwrap_or(name);
        if !(src.starts_with("folder_") || src.starts_with("mapper_")) {
            continue;
        }
        let Some(body) = m.value.body.as_ref() else {
            continue;
        };
        // Find the `for` loop and read its `i < N` test.
        for s in &body.statements {
            if let JsStmt::ForStatement(f) = s
                && let Some(JsExpr::BinaryExpression(b)) = f.test.as_ref().map(ast::unparen)
                && let JsExpr::NumericLiteral(n) = ast::unparen(&b.right)
                && let Some(bound) = ast::number_as::<u32>(n.value)
            {
                out.insert(name.to_owned(), bound);
            }
        }
    }
    out
}

/// Circuit parameter names (the emitted locals, e.g. `key_0`), with the
/// threaded `context` / `partialProofData` dropped. Impure circuits take
/// `(context, partialProofData, …args)`; pure ones take `(…args)`.
pub fn circuit_params(func: &Function<'_>) -> Vec<String> {
    func.params
        .items
        .iter()
        .filter_map(|p| match &p.pattern {
            oxc_ast::ast::BindingPattern::BindingIdentifier(id) => {
                Some(id.name.as_str().to_owned())
            }
            _ => None,
        })
        .filter(|n| n != "context" && n != "partialProofData")
        .collect()
}

/// A method of the contract class by its emitted name (e.g. `_owner_0`).
pub fn find_method<'a, 'p>(class: &'p Class<'a>, name: &str) -> Option<&'p Function<'a>> {
    class.body.body.iter().find_map(|el| match el {
        ClassElement::MethodDefinition(m) => {
            (ast::key_name(&m.key) == Some(name)).then_some(m.value.as_ref())
        }
        _ => None,
    })
}

/// Lift every `queryLedgerState` op-array reachable in a method body, in
/// source order.
pub fn method_op_arrays(func: &Function<'_>, desc: &Descriptors) -> Result<Vec<Vec<VmInstr>>> {
    let Some(body) = func.body.as_ref() else {
        return Ok(Vec::new());
    };
    let mut collector = OpArrayCollector {
        desc,
        out: Vec::new(),
        _marker: PhantomData,
    };
    collector.visit_function_body(body);
    collector.out.into_iter().collect()
}

struct OpArrayCollector<'a, 'd> {
    desc: &'d Descriptors,
    out: Vec<Result<Vec<VmInstr>>>,
    _marker: PhantomData<&'a ()>,
}

impl<'a> Visit<'a> for OpArrayCollector<'a, '_> {
    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if ast::member_chain(&it.callee).as_deref()
            == Some(&["__compactRuntime", "queryLedgerState"][..])
            && let Some(Argument::ArrayExpression(arr)) = it.arguments.get(2)
        {
            self.out.push(lift_op_array(arr, self.desc, false));
        }
        walk_call_expression(self, it);
    }
}
