//! Assemble a complete [`MoonIr`] from a stock-compactc contract
//! directory (`contract/index.js` + `compiler/contract-info.json`).
//!
//! This is the lifter's top-level entry: it wires together the
//! descriptor table (index.js), the version/ledger/witness sections
//! (contract-info.json), the reconstructed natives + circuits with
//! type-inferred bodies, and the constructor.

use std::path::Path;

use moonproof_ir::RuntimeValue;
use moonproof_ir::ir::{
    Argument, CircuitBody, Constructor, Expression, MoonIr, Native, PathElement, StateValue,
    Statement, TupleItem, TypeDescriptor,
};
use oxc_allocator::Allocator;
use oxc_ast::ast::{Class, ClassElement, Function, Program, Statement as JsStmt};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ast_util as ast;
use crate::circuit;
use crate::contract_info::{CiCircuitSig, ContractInfo};
use crate::descriptors::Descriptors;
use crate::error::{LiftError, Result};
use crate::infer::{self, CircuitDefRef, Sig, Sigs};
use crate::lift_ctx::LiftCtx;
use crate::{parse, stmt};

/// The witness + JS-helper method source names that are not circuits.
/// Natives are classified structurally by [`native_host_fn`] before
/// this set is consulted; the remainder are the witness wrappers and
/// compactc's `==`/map/fold helpers.
fn non_circuit_names(ci: &ContractInfo) -> FxHashSet<String> {
    let mut s: FxHashSet<String> = ci.witnesses.iter().map(|w| w.name.clone()).collect();
    for n in ["equal", "mapper", "folder"] {
        s.insert(n.to_owned());
    }
    s
}

/// Signature-table key for the constructor, which takes part in the
/// signature fixed-point like a circuit. `constructor` is a Compact
/// keyword, so no circuit can share it.
const CONSTRUCTOR_SIG: &str = "constructor";

/// `_X_0` → `X`.
fn source_name(method: &str) -> &str {
    let s = method.strip_prefix('_').unwrap_or(method);
    match s.rsplit_once('_') {
        Some((h, suf)) if !suf.is_empty() && suf.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => s,
    }
}

/// Lift a stock contract directory into a [`MoonIr`].
pub fn lift_index_js(contract_dir: &Path) -> Result<MoonIr> {
    let js_path = contract_dir.join("contract/index.js");
    let source = std::fs::read_to_string(&js_path).map_err(|source| LiftError::Io {
        path: js_path.clone(),
        source,
    })?;
    let info = ContractInfo::load(&contract_dir.join("compiler/contract-info.json"))?;

    let allocator = Allocator::with_capacity(source.len().saturating_mul(2));
    let program = parse::parse_module(&allocator, &source, &js_path)?;
    let descriptors = Descriptors::extract_with_enums(&program, info.enums())?;
    let typed_path = contract_dir.join(TYPED_IR_FILE);
    match std::fs::read_to_string(&typed_path) {
        Ok(text) => {
            let tree = read_typed_ir(&text, &typed_path)?;
            let parts = js_parts(&program, &descriptors, &info)?;
            crate::typed::assemble(&tree, parts, &descriptors, &info)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            assemble(&program, &descriptors, &info)
        }
        Err(source) => Err(LiftError::Io {
            path: typed_path,
            source,
        }),
    }
}

/// Where compactc's typed program sits in a compile's output directory.
pub const TYPED_IR_FILE: &str = "compiler/typed-ir.sexp";

fn read_typed_ir(text: &str, path: &Path) -> Result<crate::sexp::Sexp> {
    let mut data = crate::sexp::read_all(text)
        .map_err(|e| LiftError::shape("typed-ir", format!("{}: {e}", path.display())))?;
    match data.len() {
        1 => Ok(data.remove(0)),
        n => Err(LiftError::shape(
            "typed-ir",
            format!("{} holds {n} data, expected one program", path.display()),
        )),
    }
}

/// Lift stock `compactc` outputs (`contract/index.js` + `contract-info.json`)
/// directly from in-memory strings (for browser WASM and tests).
pub fn lift_index_js_from_sources(js_source: &str, contract_info_json: &str) -> Result<MoonIr> {
    let js_path = Path::new("contract/index.js");
    let info_path = Path::new("compiler/contract-info.json");
    let info = ContractInfo::from_bytes(contract_info_json.as_bytes(), info_path)?;
    let allocator = Allocator::with_capacity(js_source.len().saturating_mul(2));
    let program = parse::parse_module(&allocator, js_source, js_path)?;
    let descriptors = Descriptors::extract_with_enums(&program, info.enums())?;
    assemble(&program, &descriptors, &info)
}

/// Lift from in-memory compactc outputs (for browser WASM): the
/// contents of `contract/index.js`, `compiler/contract-info.json` and
/// [`TYPED_IR_FILE`].
///
/// # Errors
///
/// When any input does not parse, or the three disagree.
pub fn lift_from_sources(
    js_source: &str,
    contract_info_json: &str,
    typed_ir: &str,
) -> Result<MoonIr> {
    let js_path = Path::new("contract/index.js");
    let info = ContractInfo::from_bytes(
        contract_info_json.as_bytes(),
        Path::new("compiler/contract-info.json"),
    )?;
    let allocator = Allocator::with_capacity(js_source.len().saturating_mul(2));
    let program = parse::parse_module(&allocator, js_source, js_path)?;
    let descriptors = Descriptors::extract_with_enums(&program, info.enums())?;
    let tree = read_typed_ir(typed_ir, Path::new(TYPED_IR_FILE))?;
    let parts = js_parts(&program, &descriptors, &info)?;
    crate::typed::assemble(&tree, parts, &descriptors, &info)
}

/// What the JS emit contributes to a lift before any typing: the class
/// methods in emit order, the natives table, which methods the circuit
/// registry exports, and the constructor's resets, registrations and
/// untyped body.
pub(crate) struct JsParts {
    pub methods: Vec<JsMethod>,
    pub natives: Vec<Native>,
    /// Exported method (or pure circuit name) → export name.
    pub exported_methods: FxHashMap<String, String>,
    pub ctor: ConstructorParts,
}

/// One class method of the emitted contract, in emit order.
pub(crate) struct JsMethod {
    /// The emitted name, `_name_N`.
    pub method: String,
    /// The source name, `name`.
    pub name: String,
    pub kind: JsMethodKind,
}

pub(crate) enum JsMethodKind {
    /// Index into [`JsParts::natives`].
    Native(usize),
    /// A circuit body, lifted from the JS without types.
    Circuit {
        uniq: u64,
        body: Box<Statement>,
        params: Vec<String>,
        pure: bool,
    },
    /// A witness wrapper, or a helper the printer generates
    /// (`_equal_N`, `_folder_N`, `_mapper_N`).
    Other,
}

/// Collect [`JsParts`] from a parsed emit.
pub(crate) fn js_parts(
    program: &Program<'_>,
    descriptors: &Descriptors,
    info: &ContractInfo,
) -> Result<JsParts> {
    let class = circuit::find_contract_class(program)
        .ok_or_else(|| LiftError::shape("contract", "no `class Contract`"))?;
    let folders = circuit::folder_lengths(class);
    let skip = non_circuit_names(info);

    let mut native_uniqs = std::collections::HashMap::new();
    let mut circuit_uniqs = std::collections::HashMap::new();
    let mut natives = Vec::new();
    let mut pending: Vec<(String, String, Option<&Function<'_>>)> = Vec::new();
    let mut next_circuit_uniq: u64 = 0;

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
        let func = m.value.as_ref();
        let src = source_name(method);
        if let Some((host_call, host)) = native_host_fn(func) {
            let uniq = u64::try_from(natives.len()).expect("native count fits u64");
            native_uniqs.insert(method.to_owned(), uniq);
            natives.push(lift_native_from_call(
                src,
                uniq,
                host_call,
                host,
                descriptors,
            )?);
            pending.push((method.to_owned(), src.to_owned(), None));
            continue;
        }
        if skip.contains(src) || func.body.is_none() {
            pending.push((method.to_owned(), src.to_owned(), None));
            continue;
        }
        circuit_uniqs.insert(method.to_owned(), next_circuit_uniq);
        next_circuit_uniq += 1;
        pending.push((method.to_owned(), src.to_owned(), Some(func)));
    }

    let ctx = LiftCtx::new(descriptors, &info.ledger)
        .with_folders(folders)
        .with_natives(native_uniqs.clone())
        .with_circuits(circuit_uniqs.clone())
        .with_contract_types(info.contract_types());

    let mut methods = Vec::with_capacity(pending.len());
    for (method, name, func) in pending {
        let kind = if let Some(&i) = native_uniqs.get(&method) {
            JsMethodKind::Native(usize::try_from(i).expect("native index fits usize"))
        } else if let Some(func) = func
            && let Some(b) = func.body.as_ref()
        {
            JsMethodKind::Circuit {
                uniq: circuit_uniqs[&method],
                body: Box::new(stmt::lift_body(b, &ctx)?),
                params: circuit::circuit_params(func),
                pure: !threads_context(func),
            }
        } else {
            JsMethodKind::Other
        };
        methods.push(JsMethod { method, name, kind });
    }

    Ok(JsParts {
        methods,
        natives,
        exported_methods: exported_method_names(class),
        ctor: lift_constructor(class, &ctx, info)?,
    })
}

/// Assemble from already-parsed inputs (shared with tests).
pub fn assemble(
    program: &Program<'_>,
    descriptors: &Descriptors,
    info: &ContractInfo,
) -> Result<MoonIr> {
    let JsParts {
        methods,
        natives,
        exported_methods,
        ctor,
    } = js_parts(program, descriptors, info)?;

    let exported: FxHashMap<&str, &CiCircuitSig> =
        info.circuits.iter().map(|c| (c.name.as_str(), c)).collect();

    let method_bodies: Vec<MethodBody> = methods
        .into_iter()
        .filter_map(|m| match m.kind {
            JsMethodKind::Circuit {
                uniq,
                body,
                params,
                pure,
            } => {
                let known = known_signature(&exported, &m.name, params.len());
                Some(MethodBody {
                    method: m.method,
                    name: m.name,
                    uniq: Some(uniq),
                    body: *body,
                    params,
                    pure,
                    known,
                })
            }
            JsMethodKind::Native(_) | JsMethodKind::Other => None,
        })
        .collect();

    // Recover every signature (and per-body ref seeds), then re-type each
    // body once using those pre-computed seeds.
    let (sigs, ref_seeds) = infer_all_signatures(
        &method_bodies,
        &ctor.params,
        &ctor.body,
        descriptors,
        &natives,
        info,
    );
    let ctor_seeds = ref_seeds.last().map_or(&[][..], Vec::as_slice);

    let circuits = method_bodies
        .into_iter()
        .enumerate()
        .map(|(ci, m)| {
            let seeds = ref_seeds.get(ci).map_or(&[][..], Vec::as_slice);
            typed_circuit(m, &sigs, seeds, &exported_methods, &exported)
        })
        .collect();

    let constructor = type_constructor(ctor, info, &sigs, ctor_seeds);

    Ok(MoonIr {
        contracts: info.contract_types(),
        schema_version: moonproof_ir::SCHEMA_VERSION,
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
        frontend: None,
        debug_info: None,
        capabilities: None,
        workflows: Vec::new(),
        privacy: None,
        type_roles: indexmap::IndexMap::new(),
    })
}

fn infer_all_signatures(
    method_bodies: &[MethodBody],
    ctor_params: &[String],
    ctor_body: &Statement,
    descriptors: &Descriptors,
    natives: &[Native],
    info: &ContractInfo,
) -> (Sigs, Vec<Vec<(String, TypeDescriptor)>>) {
    let mut seeded = Sigs::from_contract_info(info)
        .with_struct_natives(descriptors)
        .with_natives(natives);
    let mut defs: Vec<CircuitDefRef<'_>> = Vec::with_capacity(method_bodies.len() + 1);
    for m in method_bodies {
        if let Some(known) = &m.known {
            seeded
                .0
                .entry(m.name.clone())
                .or_insert_with(|| known.clone());
        }
        defs.push(CircuitDefRef {
            name: &m.name,
            uniq: m.uniq,
            params: &m.params,
            body: &m.body,
            known: m.known.as_ref(),
        });
    }
    defs.push(CircuitDefRef {
        name: CONSTRUCTOR_SIG,
        uniq: None,
        params: ctor_params,
        body: ctor_body,
        known: None,
    });
    infer::infer_signatures_borrowed_with_seeds(&defs, seeded)
}

fn known_signature(
    exported: &FxHashMap<&str, &CiCircuitSig>,
    src: &str,
    arity: usize,
) -> Option<Sig> {
    exported
        .get(src)
        .map(|c| Sig {
            args: c.arguments.iter().map(|a| a.arg_type.clone()).collect(),
            result: c.result_type.clone(),
        })
        .or_else(|| crate::stdlib::signature(src).filter(|sig| sig.args.len() == arity))
}

/// A lifted circuit method awaiting its signature: method name `_X_0`,
/// source name `X`, body, params, and whether it is pure.
struct MethodBody {
    method: String,
    name: String,
    uniq: Option<u64>,
    body: Statement,
    params: Vec<String>,
    pure: bool,
    known: Option<Sig>,
}

fn typed_circuit(
    m: MethodBody,
    sigs: &Sigs,
    ref_seeds: &[(String, TypeDescriptor)],
    exported_methods: &FxHashMap<String, String>,
    exported: &FxHashMap<&str, &CiCircuitSig>,
) -> CircuitBody {
    let MethodBody {
        method,
        name,
        uniq,
        body,
        params,
        pure,
        known: _,
    } = m;
    let sig = sigs.for_call(&name, uniq);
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
    let arg_env: Vec<(String, TypeDescriptor)> = params
        .iter()
        .cloned()
        .zip(arguments.iter().map(|a| a.arg_type.clone()))
        .collect();
    let typed = infer::infer_body_with_seeds(body, &result_type, &arg_env, sigs, ref_seeds);
    // Body var-refs name parameters by their JS-gensym local (`X_0`);
    // the executor binds arguments by the canonical descriptor name
    // (`X`). Rename every parameter reference to its canonical name so
    // the lifted IR is bindable, not just structurally faithful.
    let param_map: FxHashMap<String, String> = params
        .into_iter()
        .zip(&arguments)
        .filter(|(p, a)| p != &a.name)
        .map(|(p, a)| (p, a.name.clone()))
        .collect();
    let typed = rename_param_refs(typed, &param_map);

    // `exported_methods` holds `_X_N` method names for circuits the
    // registry dispatches to directly, and bare source names for the
    // pure ones it routes through `pureCircuits`.
    let is_exported =
        exported_methods.contains_key(&method) || exported_methods.contains_key(&name);
    let is_proof = is_exported && exported.get(name.as_str()).map_or(!pure, |c| c.proof);
    CircuitBody {
        internal_name: name.clone(),
        name,
        // Self-consistent uniq (compactc's gensym values are not in
        // the JS); call sites name the same one.
        internal_uniq: uniq,
        exported: is_exported,
        pure,
        proof: is_proof,
        arguments,
        result_type,
        body: typed,
    }
}

/// Rename every parameter reference in a lifted body from its JS-gensym
/// local name to the canonical argument name. Targets only `var` reads,
/// `assign` writes, and the `var` expressions embedded in vm-op `ref`
/// units — local `const` bindings keep their self-consistent JS names.
///
/// Walks the AST in place (instead of round-tripping through
/// `serde_json::Value`) so `RuntimeValue::Bytes` literals stay raw bytes
/// and are never degraded into hex strings.
pub(crate) fn rename_body(body: Statement, map: &FxHashMap<String, String>) -> Statement {
    rename_param_refs(body, map)
}

fn rename_param_refs(mut body: Statement, map: &FxHashMap<String, String>) -> Statement {
    if !map.is_empty() {
        rename_stmt(&mut body, map);
    }
    body
}

fn rename_stmt(stmt: &mut Statement, map: &FxHashMap<String, String>) {
    match stmt {
        Statement::Seq { items } => {
            for item in items {
                rename_stmt(item, map);
            }
        }
        Statement::If { cond, then, r#else } => {
            rename_expr(cond, map);
            rename_stmt(then, map);
            if let Some(el) = r#else {
                rename_stmt(el, map);
            }
        }
        Statement::Const { value, .. } | Statement::Expr { value } => rename_expr(value, map),
        Statement::ConstDestructure { .. } | Statement::Unimplemented | Statement::Noop => {}
    }
}

fn rename_tuple_items(items: &mut [TupleItem], map: &FxHashMap<String, String>) {
    for item in items {
        rename_expr(&mut item.value, map);
    }
}

fn rename_exprs(exprs: &mut [Expression], map: &FxHashMap<String, String>) {
    for expr in exprs {
        rename_expr(expr, map);
    }
}

fn rename_rvs(rvs: &mut [RuntimeValue], map: &FxHashMap<String, String>) {
    for rv in rvs {
        rename_rv(rv, map);
    }
}

#[allow(clippy::too_many_lines)]
fn rename_expr(expr: &mut Expression, map: &FxHashMap<String, String>) {
    match expr {
        Expression::Var { name } => {
            if let Some(canon) = map.get(name.as_str()) {
                *name = canon.clone();
            }
        }
        Expression::Assign { name, value } => {
            if let Some(canon) = map.get(name.as_str()) {
                *name = canon.clone();
            }
            rename_expr(value, map);
        }
        Expression::If { cond, then, r#else } => {
            rename_expr(cond, map);
            rename_expr(then, map);
            rename_expr(r#else, map);
        }
        Expression::Tuple { items } | Expression::Vector { items } => {
            rename_tuple_items(items, map);
        }
        Expression::EltRef { value, .. }
        | Expression::TupleRef { value, .. }
        | Expression::TupleSlice { value, .. }
        | Expression::Not { value }
        | Expression::Cast { value, .. }
        | Expression::SafeCast { value, .. }
        | Expression::DowncastUnsigned { value, .. }
        | Expression::FieldToBytes { value, .. }
        | Expression::CastToField { value, .. }
        | Expression::CastFromField { value, .. }
        | Expression::CastFromBytes { value, .. }
        | Expression::VectorToBytes { value, .. }
        | Expression::BytesToVector { value, .. }
        | Expression::CastFromEnum { value, .. }
        | Expression::CastToEnum { value, .. }
        | Expression::Assert { cond: value, .. } => rename_expr(value, map),
        Expression::VectorRef {
            value: a, index: b, ..
        }
        | Expression::BytesRef {
            value: a, index: b, ..
        }
        | Expression::VectorSlice {
            value: a, start: b, ..
        }
        | Expression::BytesSlice {
            value: a, start: b, ..
        }
        | Expression::Binop {
            left: a, right: b, ..
        }
        | Expression::Eq {
            left: a, right: b, ..
        }
        | Expression::Neq {
            left: a, right: b, ..
        }
        | Expression::And { left: a, right: b }
        | Expression::Or { left: a, right: b } => {
            rename_expr(a, map);
            rename_expr(b, map);
        }
        Expression::Call {
            arguments: items, ..
        }
        | Expression::New {
            arguments: items, ..
        }
        | Expression::Seq { items } => rename_exprs(items, map),
        Expression::Emit {
            payload, vm_ops, ..
        } => {
            rename_expr(payload, map);
            rename_vm_ops(vm_ops, map);
        }
        Expression::Map {
            function,
            arguments,
            ..
        } => {
            rename_rv(function, map);
            rename_rvs(arguments, map);
        }
        Expression::Fold {
            function,
            initial,
            arguments,
            ..
        } => {
            rename_rv(function, map);
            rename_rv(initial, map);
            rename_rvs(arguments, map);
        }
        Expression::AdtOp(inv) => rename_adt_op(inv, map),
        Expression::ContractCall {
            address, arguments, ..
        } => {
            rename_expr(address, map);
            rename_exprs(arguments, map);
        }
        Expression::Literal { .. }
        | Expression::Default { .. }
        | Expression::EnumRef { .. }
        | Expression::Unimplemented => {}
    }
}

fn rename_vm_ops(vm_ops: &mut [moonproof_ir::ir::VmInstr], map: &FxHashMap<String, String>) {
    for op in vm_ops {
        for val in op.0.values_mut() {
            rename_rv(val, map);
        }
    }
}

fn rename_adt_op(inv: &mut moonproof_ir::ir::AdtOpInvocation, map: &FxHashMap<String, String>) {
    for elt in &mut inv.field_path {
        if let PathElement::Expr { value, .. } = elt {
            rename_expr(value, map);
        }
    }
    for arg in &mut inv.arguments {
        rename_expr(arg, map);
    }
    rename_vm_ops(&mut inv.vm_ops, map);
}

fn rename_rv(v: &mut RuntimeValue, map: &FxHashMap<String, String>) {
    match v {
        RuntimeValue::Object(o) => {
            let is_ref = matches!(
                o.get("expr").and_then(RuntimeValue::as_str),
                Some("var" | "assign")
            );
            if is_ref
                && let Some(RuntimeValue::String(name)) = o.get("name")
                && let Some(canon) = map.get(name.as_str())
            {
                o.insert("name".to_owned(), RuntimeValue::String(canon.clone()));
            }
            for val in o.values_mut() {
                rename_rv(val, map);
            }
        }
        RuntimeValue::Array(a) => {
            for x in a {
                rename_rv(x, map);
            }
        }
        RuntimeValue::Null
        | RuntimeValue::Bool(_)
        | RuntimeValue::Int(_)
        | RuntimeValue::Bytes(_)
        | RuntimeValue::String(_) => {}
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

fn lift_native_from_call(
    src: &str,
    uniq: u64,
    host_call: &oxc_ast::ast::CallExpression<'_>,
    host: &str,
    descriptors: &Descriptors,
) -> Result<Native> {
    let spec = crate::natives::spec(host)
        .ok_or_else(|| LiftError::shape("native", format!("unknown native `{host}`")))?;
    // A polymorphic native passes its type-parameter descriptor as the
    // host call's first argument (`__compactRuntime.<fn>(_descriptor_N, …)`).
    let poly_type = if spec.poly {
        host_call
            .arguments
            .first()
            .and_then(ast::arg_as_ident)
            .and_then(ast::descriptor_id)
            .and_then(|id| descriptors.get(id).cloned())
            .unwrap_or(TypeDescriptor::Unknown)
    } else {
        TypeDescriptor::Unknown
    };
    Ok(Native {
        name: src.to_owned(),
        internal_uniq: Some(uniq),
        host_symbol: format!("__compactRuntime.{host}"),
        intrinsic: None,
        class: spec.class.to_owned(),
        arguments: crate::natives::arguments(&spec, poly_type),
        result_type: (spec.result)(),
    })
}

/// The set of method names (`_X_N`) an exported circuit registry arrow
/// dispatches to. The constructor builds `this.circuits = { name:
/// (...args) => { … this._method_N(...) … } }`; the method each arrow
/// calls is the exported circuit's implementation.
/// The circuit registry, `this.circuits = { <export>: … }`: each method
/// an entry dispatches to, mapped to the name it is exported under. A
/// pure circuit's entry dispatches through `pureCircuits`, so it maps its
/// export name to itself.
fn exported_method_names(class: &Class<'_>) -> FxHashMap<String, String> {
    use oxc_ast::ast::{Expression as JsExpr, ObjectPropertyKind, Statement as JsStmt};
    let mut out = FxHashMap::default();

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
            let Some(key) = ast::key_name(&prop.key) else {
                continue;
            };
            let mut methods = FxHashSet::default();
            collect_this_method_calls(&prop.value, &mut methods);
            if methods.is_empty() {
                out.insert(key.to_owned(), key.to_owned());
            }
            for m in methods {
                out.insert(m, key.to_owned());
            }
        }
    }
    out
}

/// Collect every `this._method_N(...)` call target inside an expression.
fn collect_this_method_calls(e: &oxc_ast::ast::Expression<'_>, out: &mut FxHashSet<String>) {
    use oxc_ast_visit::Visit;
    struct V<'b>(&'b mut FxHashSet<String>);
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

/// The constructor as lifted from `initialState`, before typing: its
/// parameters (JS-gensym names), field resets, registered operations, and
/// untyped user body.
pub(crate) struct ConstructorParts {
    pub params: Vec<String>,
    pub init_ops: Vec<moonproof_ir::ir::Expression>,
    pub register_operations: Vec<String>,
    pub body: Statement,
}

/// Lift the constructor from the `initialState` method.
///
/// print-typescript.ss emits `initialState` as argument binding and
/// validation glue, state and context setup ending in
/// `const partialProofData = {…}`, one `resetToDefault` ledger query per
/// ledger field (→ `init-ops`), the user constructor body lowered like a
/// circuit body, and finally the `state.data = …` commit and `return`.
fn lift_constructor(
    class: &Class<'_>,
    ctx: &LiftCtx<'_>,
    info: &ContractInfo,
) -> Result<ConstructorParts> {
    use moonproof_ir::ir::Expression;

    let init = class.body.body.iter().find_map(|el| match el {
        ClassElement::MethodDefinition(m) => {
            (ast::key_name(&m.key) == Some("initialState")).then_some(m.value.as_ref())
        }
        _ => None,
    });
    let unit = Statement::Expr {
        value: Expression::Tuple { items: Vec::new() },
    };
    let Some(func) = init else {
        return Ok(ConstructorParts {
            params: Vec::new(),
            init_ops: Vec::new(),
            register_operations: Vec::new(),
            body: unit,
        });
    };
    let statements: &[JsStmt<'_>] = func.body.as_ref().map_or(&[], |b| &b.statements);

    // Registered operations come from the `state.setOperation('<name>',
    // …)` calls the constructor emits, not from the contract-info
    // circuit list: a pure circuit is exported but never registered, so
    // deriving the list from contract-info over-reports it.
    let mut register_operations = collect_set_operations(statements)?;
    register_operations.sort();

    let params = constructor_params(func, statements);

    let start = statements
        .iter()
        .position(|s| declares(s, "partialProofData"))
        .map(|i| i + 1)
        .ok_or_else(|| LiftError::shape("constructor", "no `partialProofData` declaration"))?;
    let rest = &statements[start..];
    let resets = rest
        .get(..info.ledger.len())
        .ok_or_else(|| LiftError::shape("constructor", "fewer statements than ledger resets"))?;
    let mut init_ops = Vec::with_capacity(resets.len());
    for s in resets {
        let arr = ledger_query_ops(s)
            .ok_or_else(|| LiftError::shape("constructor", "ledger reset is not a ledger query"))?;
        let vm_ops = crate::vmops::lift_op_array(arr, ctx.descriptors, true)?;
        init_ops.push(Expression::AdtOp(adt_op_reset(vm_ops, ctx)?));
    }

    let user = &rest[resets.len()..];
    let user = match user {
        [body @ .., commit, JsStmt::ReturnStatement(_)] if commits_state(commit) => body,
        _ => {
            return Err(LiftError::shape(
                "constructor",
                "body does not end in the state commit and return",
            ));
        }
    };
    // The IR body is the user statement followed by the unit return.
    let body = if user.is_empty() {
        unit
    } else {
        Statement::Seq {
            items: vec![stmt::lift_statements(user, ctx)?, unit],
        }
    };

    Ok(ConstructorParts {
        params,
        init_ops,
        register_operations,
        body,
    })
}

/// Type a lifted constructor against the recovered signatures, which
/// carry its parameter types under [`CONSTRUCTOR_SIG`].
fn type_constructor(
    parts: ConstructorParts,
    info: &ContractInfo,
    sigs: &Sigs,
    ref_seeds: &[(String, TypeDescriptor)],
) -> Constructor {
    let unit = TypeDescriptor::Tuple { types: Vec::new() };
    let sig = sigs.0.get(CONSTRUCTOR_SIG);
    let arguments: Vec<Argument> = parts
        .params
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
    let arg_env: Vec<(String, TypeDescriptor)> = parts
        .params
        .iter()
        .cloned()
        .zip(arguments.iter().map(|a| a.arg_type.clone()))
        .collect();
    let body = infer::infer_body_with_seeds(parts.body, &unit, &arg_env, sigs, ref_seeds);
    let param_map: FxHashMap<String, String> = parts
        .params
        .iter()
        .zip(&arguments)
        .filter(|(p, a)| *p != &a.name)
        .map(|(p, a)| (p.clone(), a.name.clone()))
        .collect();
    let body = rename_param_refs(body, &param_map);

    Constructor {
        arguments,
        initial_state: build_initial_state(&info.ledger),
        init_ops: parts.init_ops,
        register_operations: parts.register_operations,
        body,
    }
}

/// Build the nested `StateValue::Array` skeleton of `Null` leaves matching
/// every `LedgerField.index` path (handles both flat `[i]` and nested module
/// `[m, i, …]` layouts).
pub(crate) fn build_initial_state(ledger: &[moonproof_ir::ir::LedgerField]) -> StateValue {
    fn insert_path(node: &mut StateValue, path: &[u32]) {
        let Some((&head, rest)) = path.split_first() else {
            return;
        };
        if !matches!(node, StateValue::Array { .. }) {
            *node = StateValue::Array { items: Vec::new() };
        }
        let StateValue::Array { items } = node else {
            unreachable!();
        };
        let idx = head as usize;
        if items.len() <= idx {
            items.resize_with(idx + 1, || StateValue::Null);
        }
        if !rest.is_empty() {
            insert_path(&mut items[idx], rest);
        }
    }
    let mut root = StateValue::Array { items: Vec::new() };
    for field in ledger {
        insert_path(&mut root, &field.index);
    }
    root
}

/// Reconstruct a `resetToDefault` ADT-Op from a constructor reset recipe.
fn adt_op_reset(
    vm_ops: Vec<moonproof_ir::ir::VmInstr>,
    ctx: &LiftCtx<'_>,
) -> Result<moonproof_ir::ir::AdtOpInvocation> {
    crate::adt_op::reconstruct_reset(vm_ops, ctx)
}

/// The constructor parameters, bound in order as `const X = args[i]` for
/// `i ≥ 1`, where `args` is `initialState`'s rest parameter and `args[0]`
/// is the constructor context.
fn constructor_params(func: &Function<'_>, statements: &[JsStmt<'_>]) -> Vec<String> {
    let Some(rest) = func
        .params
        .rest
        .as_ref()
        .and_then(|r| r.rest.argument.get_binding_identifier())
    else {
        return Vec::new();
    };
    statements
        .iter()
        .filter_map(|s| {
            let JsStmt::VariableDeclaration(decl) = s else {
                return None;
            };
            let d = decl.declarations.first()?;
            let id = d.id.get_binding_identifier()?;
            let oxc_ast::ast::Expression::ComputedMemberExpression(m) = d.init.as_ref()? else {
                return None;
            };
            let oxc_ast::ast::Expression::NumericLiteral(i) = &m.expression else {
                return None;
            };
            (ast::as_ident(&m.object) == Some(rest.name.as_str()) && i.value >= 1.0)
                .then(|| id.name.as_str().to_owned())
        })
        .collect()
}

fn declares(s: &JsStmt<'_>, name: &str) -> bool {
    matches!(s, JsStmt::VariableDeclaration(decl)
    if decl.declarations.iter().any(|d| {
        d.id.get_binding_identifier().is_some_and(|id| id.name == name)
    }))
}

/// The op-array of a `__compactRuntime.queryLedgerState(…)` statement.
fn ledger_query_ops<'b>(s: &'b JsStmt<'_>) -> Option<&'b oxc_ast::ast::ArrayExpression<'b>> {
    let JsStmt::ExpressionStatement(es) = s else {
        return None;
    };
    let call = ast::as_call(&es.expression)?;
    if ast::member_chain(&call.callee).as_deref()
        != Some(&["__compactRuntime", "queryLedgerState"][..])
    {
        return None;
    }
    match call.arguments.get(2)? {
        oxc_ast::ast::Argument::ArrayExpression(arr) => Some(arr.as_ref()),
        _ => None,
    }
}

/// `state.data = new __compactRuntime.ChargedState(…)`.
fn commits_state(s: &JsStmt<'_>) -> bool {
    let JsStmt::ExpressionStatement(es) = s else {
        return false;
    };
    let oxc_ast::ast::Expression::AssignmentExpression(a) = ast::unparen(&es.expression) else {
        return false;
    };
    ast::as_new(&a.right).is_some_and(|n| {
        ast::member_chain(&n.callee).as_deref() == Some(&["__compactRuntime", "ChargedState"][..])
    })
}

/// Circuit names registered by `…setOperation('<name>', …)` in the
/// constructor body.
fn collect_set_operations(statements: &[JsStmt<'_>]) -> Result<Vec<String>> {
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
