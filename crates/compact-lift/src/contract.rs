//! Assemble a complete [`RuntimeIr`] from a stock-compactc contract
//! directory (`contract/index.js` + `compiler/contract-info.json`).
//!
//! This is the lifter's top-level entry: it wires together the
//! descriptor table (index.js), the version/ledger/witness sections
//! (contract-info.json), the reconstructed natives + circuits with
//! type-inferred bodies, and the constructor.

use std::collections::HashSet;
use std::path::Path;

use moonproof_runtime_ir::ir::{
    Argument, CircuitBody, Constructor, Native, RuntimeIr, StateValue, Statement, TypeDescriptor,
};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Class, ClassElement, Function, Program};

use crate::ast_util as ast;
use crate::circuit;
use crate::contract_info::ContractInfo;
use crate::descriptors::Descriptors;
use crate::error::{LiftError, Result};
use crate::infer::{self, CircuitDef, Sig, Sigs};
use crate::lift_ctx::LiftCtx;
use crate::{parse, stmt};

/// The witness + JS-helper method source names that are not circuits.
/// Natives are classified structurally by [`native_host_fn`] before
/// this set is consulted; the remainder are the witness wrappers and
/// compactc's `==`/map/fold helpers.
fn non_circuit_names(ci: &ContractInfo) -> HashSet<String> {
    let mut s: HashSet<String> = ci.witnesses.iter().map(|w| w.name.clone()).collect();
    for n in ["equal", "mapper", "folder"] {
        s.insert(n.to_owned());
    }
    s
}

/// `_X_0` → `X`.
fn source_name(method: &str) -> &str {
    let s = method.strip_prefix('_').unwrap_or(method);
    match s.rsplit_once('_') {
        Some((h, suf)) if !suf.is_empty() && suf.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => s,
    }
}

/// Lift a stock contract directory into a [`RuntimeIr`].
pub fn lift_index_js(contract_dir: &Path) -> Result<RuntimeIr> {
    let js_path = contract_dir.join("contract/index.js");
    let source = std::fs::read_to_string(&js_path).map_err(|source| LiftError::Io {
        path: js_path.clone(),
        source,
    })?;
    let info = ContractInfo::load(&contract_dir.join("compiler/contract-info.json"))?;

    let allocator = Allocator::default();
    let program = parse::parse_module(&allocator, &source, &js_path)?;
    let descriptors = Descriptors::extract(&program)?;
    assemble(&program, &descriptors, &info)
}

/// Assemble from already-parsed inputs (shared with tests).
pub fn assemble(
    program: &Program<'_>,
    descriptors: &Descriptors,
    info: &ContractInfo,
) -> Result<RuntimeIr> {
    let class = circuit::find_contract_class(program)
        .ok_or_else(|| LiftError::shape("contract", "no `class Contract`"))?;
    let folders = circuit::folder_lengths(class);
    let ctx = LiftCtx::new(descriptors, &info.ledger)
        .with_folders(folders)
        .with_natives(native_uniqs(class))
        .with_contract_types(info.contract_types());

    let skip = non_circuit_names(info);
    let exported: HashSet<&str> = info.circuits.iter().map(|c| c.name.as_str()).collect();

    // Lift natives from their wrapper methods.
    let mut natives = Vec::new();
    // Lift circuit bodies + collect defs for the signature fixed-point.
    // Each entry: (method name `_X_0`, source name `X`, body, params, pure).
    let mut defs: Vec<CircuitDef> = Vec::new();
    let mut method_bodies: Vec<(String, String, Statement, Vec<String>, bool)> = Vec::new();

    for el in &class.body.body {
        let ClassElement::MethodDefinition(m) = el else {
            continue;
        };
        let Some(method) = ast::key_name(&m.key) else {
            continue;
        };
        if method == "constructor" || method == "initialState" {
            continue;
        }
        let src = source_name(method);
        let func = m.value.as_ref();

        if let Some(&uniq) = ctx.natives.get(method) {
            natives.push(lift_native(src, uniq, func, descriptors)?);
            continue;
        }
        if skip.contains(src) {
            continue;
        }

        let body = match func.body.as_ref() {
            Some(b) => stmt::lift_body(b, &ctx)?,
            None => continue,
        };
        let params = circuit::circuit_params(func);
        let pure = !threads_context(func);
        let known = exported.contains(src).then(|| {
            let c = info.circuits.iter().find(|c| c.name == src).unwrap();
            Sig {
                args: c.arguments.iter().map(|a| a.arg_type.clone()).collect(),
                result: c.result_type.clone(),
            }
        });
        defs.push(CircuitDef {
            name: src.to_owned(),
            params: params.clone(),
            body: body.clone(),
            known,
        });
        method_bodies.push((method.to_owned(), src.to_owned(), body, params, pure));
    }

    // Recover every signature, then re-type each body with it.
    let sigs = infer::infer_signatures(
        &defs,
        Sigs::from_contract_info(info)
            .with_struct_natives(descriptors)
            .with_natives(&natives),
    );

    // The compiler emits a method per circuit — both the internal impl
    // (`_owner_0`, the read) and the exported wrapper (`_owner_1`,
    // `return this._owner_0(...)`). A method is exported iff a
    // `this.circuits.<name>` registry arrow dispatches to it.
    let exported_methods = exported_method_names(class);

    let mut circuits = Vec::new();
    for (idx, (method, name, body, params, pure)) in method_bodies.iter().enumerate() {
        let sig = sigs.0.get(name);
        let arguments: Vec<Argument> = params
            .iter()
            .enumerate()
            .map(|(i, p)| Argument {
                name: strip_suffix(p).to_owned(),
                arg_type: sig
                    .and_then(|s| s.args.get(i))
                    .cloned()
                    .unwrap_or(TypeDescriptor::Unknown),
            })
            .collect();
        let result_type = sig.map_or(TypeDescriptor::Unknown, |s| s.result.clone());
        let typed = infer::infer_body(
            body.clone(),
            &result_type,
            &params
                .iter()
                .cloned()
                .zip(arguments.iter().map(|a| a.arg_type.clone()))
                .collect::<Vec<_>>(),
            &sigs,
        );
        // Body var-refs name parameters by their JS-gensym local (`X_0`);
        // the executor binds arguments by the canonical descriptor name
        // (`X`). Rename every parameter reference to its canonical name so
        // the lifted IR is bindable, not just structurally faithful.
        let param_map: std::collections::HashMap<String, String> = params
            .iter()
            .zip(&arguments)
            .map(|(p, a)| (p.clone(), a.name.clone()))
            .collect();
        let typed = rename_param_refs(typed, &param_map);

        // `exported_methods` holds `_X_N` method names for circuits the
        // registry dispatches to directly, and bare source names for the
        // pure ones it routes through `pureCircuits`.
        let is_exported = exported_methods.contains(method) || exported_methods.contains(name);
        circuits.push(CircuitBody {
            name: name.clone(),
            internal_name: name.clone(),
            // Self-consistent uniq (the fork's gensym values are not in
            // the JS); call sites match it consistently.
            internal_uniq: Some(idx as u64),
            exported: is_exported,
            pure: *pure,
            proof: is_exported,
            arguments,
            result_type,
            body: typed,
        });
    }

    let constructor = lift_constructor(class, &ctx, info, &sigs)?;

    Ok(RuntimeIr {
        contracts: info.contract_types(),
        schema_version: moonproof_runtime_ir::loader::SUPPORTED_SCHEMA_VERSION,
        compiler_version: info.compiler_version.clone(),
        language_version: info.language_version.clone(),
        runtime_version: info.runtime_version.clone(),
        ledger: info.ledger.clone(),
        witnesses: info.witnesses(),
        natives,
        circuits,
        descriptors: descriptors.table(),
        constructor,
        external_contracts: Vec::new(),
        pure_circuits: Vec::new(),
    })
}

/// Rename every parameter reference in a lifted body from its JS-gensym
/// local name to the canonical argument name. Targets only `var` reads,
/// `assign` writes, and the `var` expressions embedded in vm-op `ref`
/// units — local `const` bindings keep their self-consistent JS names.
/// Operating over the serialized form covers all those positions
/// (including the dynamically-typed vm-op bag) without per-variant churn.
fn rename_param_refs(
    body: Statement,
    map: &std::collections::HashMap<String, String>,
) -> Statement {
    if map.is_empty() {
        return body;
    }
    let mut v = serde_json::to_value(&body).expect("serialize lifted body");
    rename_var_names(&mut v, map);
    serde_json::from_value(v).expect("deserialize renamed body")
}

fn rename_var_names(v: &mut serde_json::Value, map: &std::collections::HashMap<String, String>) {
    match v {
        serde_json::Value::Object(o) => {
            let is_ref = matches!(
                o.get("expr").and_then(serde_json::Value::as_str),
                Some("var" | "assign")
            );
            if is_ref
                && let Some(serde_json::Value::String(name)) = o.get("name")
                && let Some(canon) = map.get(name)
            {
                let canon = canon.clone();
                o.insert("name".to_owned(), serde_json::Value::String(canon));
            }
            for val in o.values_mut() {
                rename_var_names(val, map);
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(|x| rename_var_names(x, map)),
        _ => {}
    }
}

fn strip_suffix(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((h, suf)) if !suf.is_empty() && suf.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => name,
    }
}

fn threads_context(func: &Function<'_>) -> bool {
    func.params.items.first().and_then(|p| match &p.pattern {
        oxc_ast::ast::BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
        _ => None,
    }) == Some("context")
}

/// Number every native wrapper method (`_ecAdd_0`, `_neg_3`, …) with
/// the `internal-uniq` its native and each of its call sites carry. The
/// executor dispatches a native call by name and then by uniq, and one
/// Compact name may cover a native per curve or field whose arguments
/// share a layout, so the name alone does not pick the right one.
fn native_uniqs(class: &Class<'_>) -> std::collections::HashMap<String, u64> {
    class
        .body
        .body
        .iter()
        .filter_map(|el| match el {
            ClassElement::MethodDefinition(m) if native_host_fn(m.value.as_ref()).is_some() => {
                ast::key_name(&m.key).map(str::to_owned)
            }
            _ => None,
        })
        .zip(0..)
        .collect()
}

/// The host call inside a native wrapper and the compact-runtime
/// function it calls, if that is a known stdlib native:
/// `const r = __compactRuntime.<native>(…)`.
fn native_host_fn<'a, 'b>(
    func: &'b Function<'a>,
) -> Option<(&'b oxc_ast::ast::CallExpression<'a>, &'b str)> {
    let body = func.body.as_ref()?;
    body.statements.iter().find_map(|s| {
        let oxc_ast::ast::Statement::VariableDeclaration(decl) = s else {
            return None;
        };
        decl.declarations.iter().find_map(|d| {
            let call = d.init.as_ref().and_then(ast::as_call)?;
            let chain = ast::member_chain(&call.callee)?;
            match chain.as_slice() {
                ["__compactRuntime", f] if crate::natives::is_native(f) => Some((call, *f)),
                _ => None,
            }
        })
    })
}

fn lift_native(
    src: &str,
    uniq: u64,
    func: &Function<'_>,
    descriptors: &Descriptors,
) -> Result<Native> {
    let (_, host) = native_host_fn(func)
        .ok_or_else(|| LiftError::shape("native", format!("`{src}` wraps no known native")))?;
    let spec = crate::natives::spec(host)
        .ok_or_else(|| LiftError::shape("native", format!("unknown native `{host}`")))?;
    // A polymorphic native passes its type-parameter descriptor as the
    // host call's first argument (`__compactRuntime.<fn>(_descriptor_N, …)`).
    let poly_type = if spec.poly {
        native_poly_type(func, descriptors).unwrap_or(TypeDescriptor::Unknown)
    } else {
        TypeDescriptor::Unknown
    };
    Ok(Native {
        name: src.to_owned(),
        internal_uniq: Some(uniq),
        host_symbol: format!("__compactRuntime.{host}"),
        class: spec.class.to_owned(),
        arguments: crate::natives::arguments(&spec, poly_type),
        result_type: (spec.result)(),
    })
}

/// The polymorphic value type of a native: the descriptor in the host
/// call's first argument (`__compactRuntime.<fn>(_descriptor_N, …)`).
fn native_poly_type(func: &Function<'_>, descriptors: &Descriptors) -> Option<TypeDescriptor> {
    let (call, _) = native_host_fn(func)?;
    let id = call
        .arguments
        .first()
        .and_then(ast::arg_as_ident)
        .and_then(ast::descriptor_id)?;
    descriptors.get(id).cloned()
}

/// The set of method names (`_X_N`) an exported circuit registry arrow
/// dispatches to. The constructor builds `this.circuits = { name:
/// (...args) => { … this._method_N(...) … } }`; the method each arrow
/// calls is the exported circuit's implementation.
fn exported_method_names(class: &Class<'_>) -> HashSet<String> {
    use oxc_ast::ast::{Expression as JsExpr, ObjectPropertyKind, Statement as JsStmt};
    let mut out = HashSet::new();

    let ctor = class.body.body.iter().find_map(|el| match el {
        ClassElement::MethodDefinition(m) => {
            (ast::key_name(&m.key) == Some("constructor")).then_some(m.value.as_ref())
        }
        _ => None,
    });
    let Some(body) = ctor.and_then(|f| f.body.as_ref()) else {
        return out;
    };

    // Find `this.circuits = { … }`.
    for s in &body.statements {
        let JsStmt::ExpressionStatement(es) = s else {
            continue;
        };
        let JsExpr::AssignmentExpression(assign) = ast::unparen(&es.expression) else {
            continue;
        };
        // Target is `this.circuits`.
        let is_circuits = matches!(
            &assign.left,
            oxc_ast::ast::AssignmentTarget::StaticMemberExpression(m)
                if m.property.name.as_str() == "circuits"
        );
        if !is_circuits {
            continue;
        }
        let JsExpr::ObjectExpression(obj) = ast::unparen(&assign.right) else {
            continue;
        };
        for p in &obj.properties {
            let ObjectPropertyKind::ObjectProperty(prop) = p else {
                continue;
            };
            let before = out.len();
            collect_this_method_calls(&prop.value, &mut out);
            // A pure circuit's entry dispatches to
            // `pureCircuits.<name>(…)`, never to a `this._<name>_N`
            // method, so nothing was collected. The property key is the
            // exported circuit's name, and a pure circuit has exactly
            // one method — record the name so the method carrying it is
            // still recognised as exported.
            if out.len() == before
                && let Some(key) = ast::key_name(&prop.key)
            {
                out.insert(key.to_owned());
            }
        }
    }
    out
}

/// Collect every `this._method_N(...)` call target inside an expression.
fn collect_this_method_calls(e: &oxc_ast::ast::Expression<'_>, out: &mut HashSet<String>) {
    use oxc_ast_visit::Visit;
    struct V<'b>(&'b mut HashSet<String>);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_call_expression(&mut self, it: &oxc_ast::ast::CallExpression<'a>) {
            if let Some(member) = ast::as_static_member(&it.callee)
                && matches!(
                    ast::unparen(&member.object),
                    oxc_ast::ast::Expression::ThisExpression(_)
                )
            {
                let name = member.property.name.as_str();
                if name.starts_with('_') {
                    self.0.insert(name.to_owned());
                }
            }
            oxc_ast_visit::walk::walk_call_expression(self, it);
        }
    }
    V(out).visit_expression(e);
}

/// Lift the constructor from the `initialState` method.
///
/// `initialState` interleaves three things: argument-validation glue (the
/// `if (…) throw` guards + context/state setup, dropped), the per-field
/// `resetToDefault` ledger writes (`queryLedgerState` calls → `init-ops`),
/// and the user constructor body (the `this._initialize_0(...)` calls).
fn lift_constructor(
    class: &Class<'_>,
    ctx: &LiftCtx<'_>,
    info: &ContractInfo,
    sigs: &Sigs,
) -> Result<Constructor> {
    use moonproof_runtime_ir::ir::Expression;
    use oxc_ast::ast::Statement as JsStmt;

    let init = class.body.body.iter().find_map(|el| match el {
        ClassElement::MethodDefinition(m) => {
            (ast::key_name(&m.key) == Some("initialState")).then_some(m.value.as_ref())
        }
        _ => None,
    });

    // Registered operations come from the `state.setOperation('<name>',
    // …)` calls the constructor emits, not from the contract-info
    // circuit list: a pure circuit is exported but never registered, so
    // deriving the list from contract-info over-reports it.
    let mut register_operations: Vec<String> = init
        .and_then(|f| f.body.as_ref())
        .map(|b| collect_set_operations(&b.statements))
        .transpose()?
        .unwrap_or_default();
    register_operations.sort();

    // initial-state: one Null leaf per ledger field, as an array.
    let initial_state = StateValue::Array {
        items: info.ledger.iter().map(|_| StateValue::Null).collect(),
    };

    let mut init_ops: Vec<Expression> = Vec::new();
    let mut body_items: Vec<Statement> = Vec::new();

    if let Some(func) = init
        && let Some(b) = func.body.as_ref()
    {
        for s in &b.statements {
            let JsStmt::ExpressionStatement(es) = s else {
                continue;
            };
            let Some(call) = ast::as_call(&es.expression) else {
                continue;
            };
            // A `queryLedgerState` call is a field reset → init-op.
            if ast::member_chain(&call.callee).as_deref()
                == Some(&["__compactRuntime", "queryLedgerState"][..])
            {
                if let Some(arr) = call.arguments.get(2).and_then(|a| match a {
                    oxc_ast::ast::Argument::ArrayExpression(arr) => Some(arr.as_ref()),
                    _ => None,
                }) {
                    let vm_ops = crate::vmops::lift_op_array(arr, ctx.descriptors, true)?;
                    init_ops.push(Expression::AdtOp(adt_op_reset(vm_ops, ctx)?));
                }
                continue;
            }
            // A `this._method_0(...)` call is the user constructor body.
            if is_this_method_call(call) {
                body_items.push(Statement::Expr {
                    value: crate::expr::lift_expr(&es.expression, ctx)?,
                });
            }
        }
    }

    // The IR body is the user statements followed by the unit return.
    body_items.push(Statement::Expr {
        value: Expression::Tuple { items: Vec::new() },
    });
    let body = if body_items.len() == 1 {
        body_items.pop().unwrap()
    } else {
        Statement::Seq { items: body_items }
    };

    // The constructor's arguments are the values its body passes to the
    // user constructor circuit (`initialize`); their names come from the
    // call's `var` arguments and their types from that circuit's sig.
    let (arguments, param_map) = constructor_args(&body, sigs);
    // Inference keys the env by the JS-gensym names the body still uses.
    let arg_env: Vec<(String, TypeDescriptor)> = param_map
        .iter()
        .map(|(raw, canon)| {
            let ty = arguments
                .iter()
                .find(|a| a.name == *canon)
                .map_or(TypeDescriptor::Unknown, |a| a.arg_type.clone());
            (raw.clone(), ty)
        })
        .collect();
    let body = infer::infer_body(
        body,
        &TypeDescriptor::Tuple { types: Vec::new() },
        &arg_env,
        sigs,
    );
    // Rename parameter references to the canonical argument names so the
    // constructor body is bindable (the body still uses `X_0` locals).
    let body = rename_param_refs(body, &param_map);

    Ok(Constructor {
        arguments,
        initial_state,
        init_ops,
        register_operations,
        body,
    })
}

/// Reconstruct a `resetToDefault` ADT-Op from a constructor reset recipe.
fn adt_op_reset(
    vm_ops: Vec<moonproof_runtime_ir::ir::VmInstr>,
    ctx: &LiftCtx<'_>,
) -> Result<moonproof_runtime_ir::ir::AdtOpInvocation> {
    crate::adt_op::reconstruct_reset(vm_ops, ctx)
}

/// The constructor arguments — the `var` operands of the user
/// constructor circuit call in the body, named by the variable and typed
/// by that circuit's recovered signature. Also returns the JS-gensym →
/// canonical name map for those `var` operands, so the body's parameter
/// references can be renamed to the bindable argument names.
fn constructor_args(
    body: &Statement,
    sigs: &Sigs,
) -> (Vec<Argument>, std::collections::HashMap<String, String>) {
    use moonproof_runtime_ir::ir::Expression;
    // Find the first user-circuit `Call` in the body.
    fn first_call(s: &Statement) -> Option<&Expression> {
        match s {
            Statement::Seq { items } => items.iter().find_map(first_call),
            Statement::Expr { value } => match value {
                Expression::Call { .. } => Some(value),
                _ => None,
            },
            _ => None,
        }
    }
    let Some(Expression::Call {
        function,
        arguments,
        ..
    }) = first_call(body)
    else {
        return (Vec::new(), std::collections::HashMap::new());
    };
    let sig = sigs.0.get(function);
    let mut map = std::collections::HashMap::new();
    let args = arguments
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let name = match a {
                Expression::Var { name } => {
                    let canon = strip_suffix(name).to_owned();
                    map.insert(name.clone(), canon.clone());
                    canon
                }
                _ => format!("arg{i}"),
            };
            Argument {
                name,
                arg_type: sig
                    .and_then(|s| s.args.get(i))
                    .cloned()
                    .unwrap_or(TypeDescriptor::Unknown),
            }
        })
        .collect();
    (args, map)
}

/// Circuit names registered by `…setOperation('<name>', …)` in the
/// constructor body.
fn collect_set_operations(statements: &[oxc_ast::ast::Statement<'_>]) -> Result<Vec<String>> {
    use oxc_ast::ast::Statement as JsStmt;
    let mut out = Vec::new();
    for s in statements {
        let JsStmt::ExpressionStatement(es) = s else {
            continue;
        };
        let Some(call) = ast::as_call(&es.expression) else {
            continue;
        };
        let Some(member) = ast::as_static_member(&call.callee) else {
            continue;
        };
        if member.property.name.as_str() != "setOperation" {
            continue;
        }
        if let Some(oxc_ast::ast::Argument::StringLiteral(name)) = call.arguments.first() {
            let name = name
                .value
                .as_str()
                .ok_or_else(|| LiftError::lone_surrogate("setOperation"))?;
            out.push(name.to_owned());
        }
    }
    Ok(out)
}

fn is_this_method_call(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    ast::as_static_member(&call.callee).is_some_and(|m| {
        matches!(
            ast::unparen(&m.object),
            oxc_ast::ast::Expression::ThisExpression(_)
        ) && m.property.name.as_str().starts_with('_')
    })
}
