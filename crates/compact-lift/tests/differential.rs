//! Differential gate: lift the descriptor table and a pure-read ledger
//! op-array from `predicate_registry/contract/index.js` (stock compactc
//! emit) and assert they are byte-for-byte structurally equal to the
//! patched fork's `runtime-ir.cbor` for the same contract.
//!
//! Pure reads (`owner`, here) lower to `dup`/`idx`/`popeq` with `align`
//! path units and carry no temporaries, so equality is exact. Write/ref
//! ops, whose temporaries the two backends name differently, are
//! compared modulo alpha-renaming in the full-circuit suite — not here.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use oxc_allocator::Allocator;
use serde_json::Value;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../test-fixtures/contracts/predicate_registry")
}

fn lift_module<'a>(
    allocator: &'a Allocator,
    source: &'a str,
) -> moonproof_compact_lift::Module<'a> {
    let path = fixture_dir().join("contract/index.js");
    moonproof_compact_lift::parse_and_resolve(allocator, source, &path).expect("parse + resolve")
}

fn fork_ir_json() -> Value {
    let ir = moonproof_runtime_ir::from_path(fixture_dir().join("runtime-ir.cbor"))
        .expect("decode fork runtime-ir.cbor");
    serde_json::to_value(&ir).expect("fork ir → json")
}

/// Recursively collect every object that carries a `vm-ops` array and
/// matches the given `(field, operation)`.
fn find_vm_ops<'a>(node: &'a Value, field: &str, operation: &str, out: &mut Vec<&'a Value>) {
    match node {
        Value::Object(map) => {
            let is_match = map.get("vm-ops").is_some()
                && map.get("field").and_then(Value::as_str) == Some(field)
                && map.get("operation").and_then(Value::as_str) == Some(operation);
            if is_match {
                out.push(&map["vm-ops"]);
            }
            for v in map.values() {
                find_vm_ops(v, field, operation, out);
            }
        }
        Value::Array(items) => {
            for v in items {
                find_vm_ops(v, field, operation, out);
            }
        }
        _ => {}
    }
}

#[test]
fn descriptor_table_matches_fork() {
    let source = std::fs::read_to_string(fixture_dir().join("contract/index.js")).unwrap();
    let allocator = Allocator::default();
    let module = lift_module(&allocator, &source);

    let lifted = serde_json::to_value(module.descriptors.table()).unwrap();
    let fork = fork_ir_json();

    assert_eq!(
        lifted, fork["descriptors"],
        "lifted descriptor table diverges from the fork's"
    );
}

#[test]
fn owner_read_op_array_matches_fork() {
    let source = std::fs::read_to_string(fixture_dir().join("contract/index.js")).unwrap();
    let allocator = Allocator::default();
    let module = lift_module(&allocator, &source);

    let class = moonproof_compact_lift::circuit::find_contract_class(&module.program)
        .expect("Contract class");
    let owner =
        moonproof_compact_lift::circuit::find_method(class, "_owner_0").expect("_owner_0 method");
    let op_arrays = moonproof_compact_lift::circuit::method_op_arrays(owner, &module.descriptors)
        .expect("lift owner op-arrays");
    assert_eq!(op_arrays.len(), 1, "owner reads the ledger exactly once");
    let lifted = serde_json::to_value(&op_arrays[0]).unwrap();

    let fork = fork_ir_json();
    let mut hits = Vec::new();
    find_vm_ops(&fork, "_owner", "read", &mut hits);
    assert!(!hits.is_empty(), "fork IR has a Cell read on _owner");
    // All `_owner` reads share the same recipe; compare against the first.
    assert_eq!(
        &lifted, hits[0],
        "lifted owner read op-array diverges from the fork's vm-ops"
    );
}

#[test]
fn contract_info_sections_match_fork() {
    let ci = moonproof_compact_lift::contract_info::ContractInfo::load(
        &fixture_dir().join("compiler/contract-info.json"),
    )
    .expect("load contract-info.json");
    let fork = fork_ir_json();

    assert_eq!(
        ci.compiler_version,
        fork["compiler-version"].as_str().unwrap()
    );
    assert_eq!(
        ci.language_version,
        fork["language-version"].as_str().unwrap()
    );
    assert_eq!(
        ci.runtime_version,
        fork["runtime-version"].as_str().unwrap()
    );

    let ledger = serde_json::to_value(&ci.ledger).unwrap();
    assert_eq!(ledger, fork["ledger"], "lifted ledger diverges from fork");

    let witnesses = serde_json::to_value(ci.witnesses()).unwrap();
    assert_eq!(
        witnesses, fork["witnesses"],
        "lifted witnesses diverge from fork"
    );
}

#[test]
fn circuit_body_is_paused_matches_fork() {
    let source = std::fs::read_to_string(fixture_dir().join("contract/index.js")).unwrap();
    let allocator = Allocator::default();
    let module = lift_module(&allocator, &source);
    let ci = moonproof_compact_lift::contract_info::ContractInfo::load(
        &fixture_dir().join("compiler/contract-info.json"),
    )
    .unwrap();
    let ctx = moonproof_compact_lift::lift_ctx::LiftCtx::new(&module.descriptors, &ci.ledger);

    let class = moonproof_compact_lift::circuit::find_contract_class(&module.program).unwrap();
    let func = moonproof_compact_lift::circuit::find_method(class, "_isPaused_0").unwrap();
    let body = func.body.as_ref().unwrap();
    let lifted = serde_json::to_value(
        moonproof_compact_lift::stmt::lift_body(body, &ctx).expect("lift _isPaused_0 body"),
    )
    .unwrap();

    // Fork: the internal `isPaused` read circuit (exported=false) whose
    // body is the Cell read on _isPaused.
    let fork = fork_ir_json();
    let fork_body = fork["circuits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "isPaused" && c["exported"] == false)
        .map(|c| &c["body"])
        .expect("fork internal isPaused circuit");

    assert_eq!(
        &lifted, fork_body,
        "lifted _isPaused_0 body diverges from fork"
    );
}

/// Project away fork-internal metadata that the executor never reads, so
/// two IRs can be compared for execution-equivalence: `function-uniq`
/// disambiguators and the adt-op inspection fields (`arguments`,
/// `field`, `field-path`, `op-class*`). `vm-ops`, `result-type`, `adt`,
/// `operation`, and all control flow are preserved.
fn project(v: &mut Value) {
    settle_defaults(v);
    project_inner(v);
}

fn project_inner(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.remove("function-uniq");
            let expr = map.get("expr").and_then(Value::as_str).map(str::to_owned);
            let stmt = map.get("stmt").and_then(Value::as_str).map(str::to_owned);
            if expr.as_deref() == Some("adt-op") {
                for k in [
                    "arguments",
                    "field",
                    "field-path",
                    "op-class",
                    "op-class-coin-index",
                    "op-class-recipient-index",
                ] {
                    map.remove(k);
                }
            }
            // Best-effort fields pending the type-inference pass — not
            // execution-critical (executor resolves elt-ref by name,
            // binds const by value, compares eq by value).
            match expr.as_deref() {
                Some("elt-ref") => {
                    map.remove("index");
                }
                Some("eq" | "neq" | "new") => {
                    map.remove("type");
                }
                Some("cast-from-bytes") => {
                    map.remove("to");
                }
                _ => {}
            }
            if stmt.as_deref() == Some("const")
                && let Some(Value::Object(b)) = map.get_mut("binding")
            {
                b.remove("type");
            }
            for val in map.values_mut() {
                project_inner(val);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(project_inner),
        _ => {}
    }
}

/// Canonicalize `{expr:"var", name}` references to first-occurrence order
/// (`v0`, `v1`, …) so the two backends' differing temp names
/// (`tmp_0` ⇄ `tmp@284`) compare equal. Mutates in place over a stable
/// pre-order walk.
fn normalize_vars(v: &mut Value) {
    fn rename(
        o: &mut serde_json::Map<String, Value>,
        map: &mut std::collections::HashMap<String, String>,
    ) {
        if let Some(Value::String(name)) = o.get("name") {
            let n = map.len();
            let canon = map
                .entry(name.clone())
                .or_insert_with(|| format!("v{n}"))
                .clone();
            o.insert("name".into(), Value::String(canon));
        }
    }
    fn walk(v: &mut Value, map: &mut std::collections::HashMap<String, String>) {
        match v {
            Value::Object(o) => {
                let expr = o.get("expr").and_then(Value::as_str).map(str::to_owned);
                let stmt = o.get("stmt").and_then(Value::as_str).map(str::to_owned);
                // Declaration sites first (pre-order ⇒ before uses).
                if stmt.as_deref() == Some("const")
                    && let Some(Value::Object(b)) = o.get_mut("binding")
                {
                    rename(b, map);
                }
                if stmt.as_deref() == Some("const-destructure")
                    && let Some(Value::Array(bs)) = o.get_mut("bindings")
                {
                    for b in bs {
                        if let Value::Object(b) = b {
                            rename(b, map);
                        }
                    }
                }
                // Use sites: `var` reads and `assign` writes both refer to
                // an existing binding by `name`.
                if expr.as_deref() == Some("var") || expr.as_deref() == Some("assign") {
                    rename(o, map);
                }
                for val in o.values_mut() {
                    walk(val, map);
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|i| walk(i, map)),
            _ => {}
        }
    }
    walk(v, &mut std::collections::HashMap::new());
}

#[test]
fn circuit_body_pause_matches_fork_projection() {
    let source = std::fs::read_to_string(fixture_dir().join("contract/index.js")).unwrap();
    let allocator = Allocator::default();
    let module = lift_module(&allocator, &source);
    let ci = moonproof_compact_lift::contract_info::ContractInfo::load(
        &fixture_dir().join("compiler/contract-info.json"),
    )
    .unwrap();
    let ctx = moonproof_compact_lift::lift_ctx::LiftCtx::new(&module.descriptors, &ci.ledger);

    let class = moonproof_compact_lift::circuit::find_contract_class(&module.program).unwrap();
    // `__pause_0` is the internal `_pause` circuit (assertNotPaused +
    // the Cell write); `_pause_0` is the exported `pause` wrapper.
    let func = moonproof_compact_lift::circuit::find_method(class, "__pause_0").unwrap();
    let body = func.body.as_ref().unwrap();
    let mut lifted = serde_json::to_value(
        moonproof_compact_lift::stmt::lift_body(body, &ctx).expect("lift __pause_0 body"),
    )
    .unwrap();
    project(&mut lifted);

    let fork = fork_ir_json();
    let mut fork_body = fork["circuits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "_pause" && c["exported"] == false)
        .map(|c| c["body"].clone())
        .expect("fork _pause circuit");
    project(&mut fork_body);

    assert_eq!(
        lifted, fork_body,
        "lifted _pause body (projected) diverges from fork"
    );
}

fn source_name(method: &str) -> &str {
    let s = method.strip_prefix('_').unwrap_or(method);
    match s.rsplit_once('_') {
        Some((h, suf)) if !suf.is_empty() && suf.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => s,
    }
}

#[test]
fn discover_unhandled_circuit_body_forms() {
    use oxc_ast::ast::ClassElement;
    let _ = |e: &ClassElement| matches!(e, ClassElement::MethodDefinition(_));
    let source = std::fs::read_to_string(fixture_dir().join("contract/index.js")).unwrap();
    let allocator = Allocator::default();
    let module = lift_module(&allocator, &source);
    let ci = moonproof_compact_lift::contract_info::ContractInfo::load(
        &fixture_dir().join("compiler/contract-info.json"),
    )
    .unwrap();
    let class = moonproof_compact_lift::circuit::find_contract_class(&module.program).unwrap();
    let folders = moonproof_compact_lift::circuit::folder_lengths(class);
    let ctx = moonproof_compact_lift::lift_ctx::LiftCtx::new(&module.descriptors, &ci.ledger)
        .with_folders(folders);

    // Witness + native wrapper methods are glue, not circuits.
    let witness_names: std::collections::HashSet<&str> =
        ci.witnesses.iter().map(|w| w.name.as_str()).collect();
    let natives: std::collections::HashSet<&str> = [
        "transientHash",
        "persistentHash",
        "degradeToTransient",
        "ownPublicKey",
        // compactc-generated JS helpers (not Compact circuits): `==`/`!=`
        // on composite types → `_equal_N`; map → `_mapper_N`; fold →
        // `_folder_N`.
        "equal",
        "mapper",
        "folder",
    ]
    .into_iter()
    .collect();

    let mut ok = 0usize;
    let mut fails: Vec<(String, String)> = Vec::new();
    for el in &class.body.body {
        let ClassElement::MethodDefinition(m) = el else {
            continue;
        };
        let Some(name) = moonproof_compact_lift::ast_util::key_name(&m.key) else {
            continue;
        };
        if name == "constructor" || name == "initialState" {
            continue;
        }
        let src = source_name(name);
        if witness_names.contains(src) || natives.contains(src) {
            continue;
        }
        let Some(body) = m.value.body.as_ref() else {
            continue;
        };
        match moonproof_compact_lift::stmt::lift_body(body, &ctx) {
            Ok(_) => ok += 1,
            Err(e) => fails.push((name.to_owned(), format!("{e}"))),
        }
    }
    eprintln!("CIRCUITS lifted OK: {ok}, failed: {}", fails.len());
    for (n, e) in &fails {
        let short: String = e.chars().take(140).collect();
        eprintln!("  FAIL {n}: {short}");
    }
}

#[test]
fn all_circuit_bodies_match_fork_projection() {
    use oxc_ast::ast::ClassElement;
    let source = std::fs::read_to_string(fixture_dir().join("contract/index.js")).unwrap();
    let allocator = Allocator::default();
    let module = lift_module(&allocator, &source);
    let ci = moonproof_compact_lift::contract_info::ContractInfo::load(
        &fixture_dir().join("compiler/contract-info.json"),
    )
    .unwrap();
    let class = moonproof_compact_lift::circuit::find_contract_class(&module.program).unwrap();
    let folders = moonproof_compact_lift::circuit::folder_lengths(class);
    let ctx = moonproof_compact_lift::lift_ctx::LiftCtx::new(&module.descriptors, &ci.ledger)
        .with_folders(folders);

    let skip = skip_set(
        &ci,
        &[
            "transientHash",
            "persistentHash",
            "degradeToTransient",
            "ownPublicKey",
            "equal",
            "mapper",
            "folder",
            // fold-using circuit: fold/map lowering pending.
            "merkleTreePathRoot",
        ],
    );

    let fork = fork_ir_json();
    let fork_circuits = fork["circuits"].as_array().unwrap();

    let mut matched = 0usize;
    let mut mismatched: Vec<String> = Vec::new();
    let mut total = 0usize;
    for el in &class.body.body {
        let ClassElement::MethodDefinition(m) = el else {
            continue;
        };
        let Some(name) = moonproof_compact_lift::ast_util::key_name(&m.key) else {
            continue;
        };
        if name == "constructor" || name == "initialState" {
            continue;
        }
        let internal = source_name(name);
        if skip.contains(internal) {
            continue;
        }
        let Some(body) = m.value.body.as_ref() else {
            continue;
        };
        let Ok(lifted_stmt) = moonproof_compact_lift::stmt::lift_body(body, &ctx) else {
            continue; // counted by the discovery test
        };
        total += 1;
        let mut lifted = serde_json::to_value(&lifted_stmt).unwrap();
        project(&mut lifted);
        normalize_vars(&mut lifted);

        // Match against any fork circuit whose internal-name equals this
        // method's source name (handles monomorphized duplicates).
        let hit = fork_circuits.iter().any(|c| {
            if c["internal-name"].as_str() != Some(internal) {
                return false;
            }
            let mut fb = c["body"].clone();
            project(&mut fb);
            normalize_vars(&mut fb);
            fb == lifted
        });
        if hit {
            matched += 1;
        } else {
            mismatched.push(internal.to_owned());
        }
    }
    eprintln!("circuit bodies matched: {matched}/{total}; mismatched: {mismatched:?}");

    // Every remaining mismatch under this (weaker than `norm`) lens
    // differs only in type-erased fields the type-inference pass will
    // fill — `corpus_full_ir_matches_fork` compares the same bodies
    // under the full execution-equivalence lens and is green, so these
    // are representational, not semantic.
    //
    // Named rather than counted: a count floor has to be lowered every
    // time the corpus grows, and lowering it is exactly how a real
    // regression slips through. With the set spelled out, a circuit
    // that starts mismatching fails here even if the total happens to
    // stay put.
    let expected_mismatches: std::collections::BTreeSet<&str> = [
        // Ownership circuits, on OpenZeppelin's witness-derived
        // `Bytes<32>` account identity (compact-contracts v0.3.0-alpha).
        "transferOwnership",
        "_transferOwnership",
        "_unsafeUncheckedTransferOwnership",
        "canonicalize",
        "isTargetZero",
        // Attestation circuits + their shared helpers.
        "merkleTreePathEntryRoot",
        "record",
        "attestAgeGte",
        "attestAgeRange",
        "attestEmailVerified",
        "attestKycGte",
        "attestUniquePersonhood",
        "attestResidencyIn",
        "attestNationalityIn",
    ]
    .into_iter()
    .collect();

    let got: std::collections::BTreeSet<&str> = mismatched.iter().map(String::as_str).collect();
    let regressed: Vec<&str> = got.difference(&expected_mismatches).copied().collect();
    assert!(
        regressed.is_empty(),
        "circuit bodies that used to match now diverge: {regressed:?}"
    );
    let fixed: Vec<&str> = expected_mismatches.difference(&got).copied().collect();
    assert!(
        fixed.is_empty(),
        "these now match — drop them from `expected_mismatches`: {fixed:?}"
    );
}

/// Like `project` but keeps the now-inferred type fields (binding/struct/
/// eq types, `default`, elt-ref index); strips only what the lifter does
/// not reconstruct exactly: `function-uniq` and adt-op operand metadata.
fn typed_project(v: &mut Value) {
    settle_defaults(v);
    typed_project_inner(v);
}

fn typed_project_inner(v: &mut Value) {
    match v {
        Value::Object(map) => {
            map.remove("function-uniq");
            if map.get("expr") == Some(&Value::String("adt-op".into())) {
                for k in [
                    "arguments",
                    "op-class",
                    "op-class-coin-index",
                    "op-class-recipient-index",
                ] {
                    map.remove(k);
                }
            }
            for val in map.values_mut() {
                typed_project_inner(val);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(typed_project_inner),
        _ => {}
    }
}

/// Flatten nested `seq` statements (`seq[a, seq[b,c]]` → `seq[a,b,c]`).
/// The compiler nests sequences around `const` scopes; nesting is
/// execution-irrelevant (items run in the same order), so the gate
/// normalizes it away.
fn flatten_seq(v: &mut Value) {
    if let Value::Object(map) = v {
        for val in map.values_mut() {
            flatten_seq(val);
        }
        if map.get("stmt") == Some(&Value::String("seq".into()))
            && let Some(Value::Array(items)) = map.get("items")
        {
            let mut out = Vec::new();
            for it in items {
                if it.get("stmt") == Some(&Value::String("seq".into()))
                    && let Some(Value::Array(inner)) = it.get("items")
                {
                    out.extend(inner.iter().cloned());
                    continue;
                }
                out.push(it.clone());
            }
            map.insert("items".into(), Value::Array(out));
        }
    } else if let Value::Array(a) = v {
        a.iter_mut().for_each(flatten_seq);
    }
}

#[test]
fn exported_circuit_bodies_typed_match_fork() {
    let source = std::fs::read_to_string(fixture_dir().join("contract/index.js")).unwrap();
    let allocator = Allocator::default();
    let module = lift_module(&allocator, &source);
    let ci = moonproof_compact_lift::contract_info::ContractInfo::load(
        &fixture_dir().join("compiler/contract-info.json"),
    )
    .unwrap();
    let ctx = moonproof_compact_lift::lift_ctx::LiftCtx::new(&module.descriptors, &ci.ledger);
    let sigs = moonproof_compact_lift::infer::Sigs::from_contract_info(&ci);
    let class = moonproof_compact_lift::circuit::find_contract_class(&module.program).unwrap();

    let fork = fork_ir_json();
    let fork_circuits = fork["circuits"].as_array().unwrap();

    let mut matched = 0usize;
    let mut total = 0usize;
    let mut miss: Vec<String> = Vec::new();
    for c in &ci.circuits {
        let method = format!("_{}_0", c.name);
        let Some(func) = moonproof_compact_lift::circuit::find_method(class, &method) else {
            continue;
        };
        let Some(body) = func.body.as_ref() else {
            continue;
        };
        let Ok(lifted_stmt) = moonproof_compact_lift::stmt::lift_body(body, &ctx) else {
            continue;
        };
        let args: Vec<(String, _)> = c
            .arguments
            .iter()
            .map(|a| (format!("{}_0", a.name), a.arg_type.clone()))
            .collect();
        let typed =
            moonproof_compact_lift::infer::infer_body(lifted_stmt, &c.result_type, &args, &sigs);
        total += 1;
        let mut lifted = serde_json::to_value(&typed).unwrap();
        typed_project(&mut lifted);
        flatten_seq(&mut lifted);
        normalize_vars(&mut lifted);
        let hit = fork_circuits.iter().any(|fc| {
            if fc["name"].as_str() != Some(c.name.as_str()) || fc["exported"] != true {
                return false;
            }
            let mut fb = fc["body"].clone();
            typed_project(&mut fb);
            flatten_seq(&mut fb);
            normalize_vars(&mut fb);
            fb == lifted
        });
        if hit {
            matched += 1;
        } else {
            miss.push(c.name.clone());
        }
    }
    eprintln!("EXPORTED typed-match: {matched}/{total}; miss: {miss:?}");
    // Ratchet: rises as the type-coercion long tail (comparison bits,
    // safe-cast widening, seq const-scope nesting) is closed.
    assert!(
        matched >= 6,
        "exported typed-match regressed below 6/{total}: {miss:?}"
    );
}

fn skip_set<'a>(
    ci: &'a moonproof_compact_lift::contract_info::ContractInfo,
    extra: &[&'a str],
) -> std::collections::HashSet<&'a str> {
    ci.witnesses
        .iter()
        .map(|w| w.name.as_str())
        .chain(extra.iter().copied())
        .collect()
}

fn lift_circuit_defs(
    class: &oxc_ast::ast::Class<'_>,
    ctx: &moonproof_compact_lift::lift_ctx::LiftCtx<'_>,
    ci: &moonproof_compact_lift::contract_info::ContractInfo,
    skip: &std::collections::HashSet<&str>,
) -> Vec<moonproof_compact_lift::infer::CircuitDef> {
    use oxc_ast::ast::ClassElement;
    let exported: std::collections::HashMap<&str, &_> =
        ci.circuits.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut defs = Vec::new();
    for el in &class.body.body {
        let ClassElement::MethodDefinition(m) = el else {
            continue;
        };
        let Some(name) = moonproof_compact_lift::ast_util::key_name(&m.key) else {
            continue;
        };
        if name == "constructor" || name == "initialState" {
            continue;
        }
        let internal = source_name(name);
        if skip.contains(internal) {
            continue;
        }
        let Some(body) = m.value.body.as_ref() else {
            continue;
        };
        let Ok(stmt) = moonproof_compact_lift::stmt::lift_body(body, ctx) else {
            continue;
        };
        let params = moonproof_compact_lift::circuit::circuit_params(&m.value);
        let known = exported
            .get(internal)
            .map(|c| moonproof_compact_lift::infer::Sig {
                args: c.arguments.iter().map(|a| a.arg_type.clone()).collect(),
                result: c.result_type.clone(),
            });
        defs.push(moonproof_compact_lift::infer::CircuitDef {
            name: internal.to_owned(),
            uniq: None,
            params,
            body: stmt,
            known,
        });
    }
    defs
}

#[test]
fn all_circuits_fixedpoint_typed_match_fork() {
    let source = std::fs::read_to_string(fixture_dir().join("contract/index.js")).unwrap();
    let allocator = Allocator::default();
    let module = lift_module(&allocator, &source);
    let ci = moonproof_compact_lift::contract_info::ContractInfo::load(
        &fixture_dir().join("compiler/contract-info.json"),
    )
    .unwrap();
    let class = moonproof_compact_lift::circuit::find_contract_class(&module.program).unwrap();
    let folders = moonproof_compact_lift::circuit::folder_lengths(class);
    let ctx = moonproof_compact_lift::lift_ctx::LiftCtx::new(&module.descriptors, &ci.ledger)
        .with_folders(folders);

    let skip = skip_set(
        &ci,
        &[
            "transientHash",
            "persistentHash",
            "degradeToTransient",
            "ownPublicKey",
            "equal",
            "mapper",
            "folder",
        ],
    );

    // Build circuit defs (classified) + lift bodies.
    let defs = lift_circuit_defs(class, &ctx, &ci, &skip);

    let sigs = moonproof_compact_lift::infer::infer_signatures(
        &defs,
        moonproof_compact_lift::infer::Sigs::from_contract_info(&ci)
            .with_struct_natives(&module.descriptors),
    );

    let fork = fork_ir_json();
    let fork_circuits = fork["circuits"].as_array().unwrap();
    let mut matched = 0usize;
    let mut miss: Vec<String> = Vec::new();
    let total = defs.len();
    for d in &defs {
        let args: Vec<(String, _)> = {
            let s = sigs.0.get(&d.name);
            d.params
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let t = s
                        .and_then(|s| s.args.get(i))
                        .cloned()
                        .unwrap_or(moonproof_runtime_ir::TypeDescriptor::Unknown);
                    (p.clone(), t)
                })
                .collect()
        };
        let result = sigs
            .0
            .get(&d.name)
            .map_or(moonproof_runtime_ir::TypeDescriptor::Unknown, |s| {
                s.result.clone()
            });
        let typed =
            moonproof_compact_lift::infer::infer_body(d.body.clone(), &result, &args, &sigs);
        let mut l = serde_json::to_value(&typed).unwrap();
        typed_project(&mut l);
        flatten_seq(&mut l);
        normalize_vars(&mut l);
        let hit = fork_circuits.iter().any(|fc| {
            if fc["internal-name"].as_str() != Some(d.name.as_str()) {
                return false;
            }
            let mut fb = fc["body"].clone();
            typed_project(&mut fb);
            flatten_seq(&mut fb);
            normalize_vars(&mut fb);
            fb == l
        });
        if hit {
            matched += 1;
        } else {
            miss.push(d.name.clone());
        }
    }
    eprintln!("FIXEDPOINT typed-match: {matched}/{total}; miss: {miss:?}");
    assert_eq!(
        matched, total,
        "circuit bodies diverge from fork (typed): {miss:?}"
    );
}

#[test]
fn full_assembly_produces_complete_ir() {
    let ir = moonproof_compact_lift::lift_index_js(&fixture_dir()).expect("lift_index_js");
    let lifted = serde_json::to_value(&ir).unwrap();
    let fork = fork_ir_json();

    // Sections that lift byte-exact.
    for k in [
        "schema-version",
        "compiler-version",
        "language-version",
        "runtime-version",
        "ledger",
        "witnesses",
        "descriptors",
    ] {
        assert_eq!(lifted[k], fork[k], "section `{k}` diverges");
    }
    // Natives reconstructed (6 in predicate_registry).
    assert_eq!(
        ir.natives.len(),
        fork["natives"].as_array().unwrap().len(),
        "native count"
    );
    // Circuit count matches the fork (35).
    assert_eq!(
        ir.circuits.len(),
        fork["circuits"].as_array().unwrap().len(),
        "circuit count"
    );
    // Round-trips through CBOR back into a typed RuntimeIr.
    let mut buf = Vec::new();
    ciborium::ser::into_writer(&ir, &mut buf).unwrap();
    let _back = moonproof_runtime_ir::from_cbor_slice(&buf).expect("cbor round-trip");
}

#[test]
fn full_assembly_all_circuit_bodies_match_fork() {
    let ir = moonproof_compact_lift::lift_index_js(&fixture_dir()).expect("lift");
    let fork = fork_ir_json();
    let fork_circuits = fork["circuits"].as_array().unwrap();

    // Every assembled circuit body must match SOME fork circuit of the
    // same internal-name + exported flag (typed; uniq/seq normalized).
    let mut miss = Vec::new();
    for c in &ir.circuits {
        let mut mine = serde_json::to_value(&c.body).unwrap();
        typed_project(&mut mine);
        flatten_seq(&mut mine);
        normalize_vars(&mut mine);
        let hit = fork_circuits.iter().any(|fc| {
            if fc["internal-name"].as_str() != Some(c.internal_name.as_str()) {
                return false;
            }
            if fc["exported"].as_bool() != Some(c.exported) {
                return false;
            }
            let mut fb = fc["body"].clone();
            typed_project(&mut fb);
            flatten_seq(&mut fb);
            normalize_vars(&mut fb);
            fb == mine
        });
        if !hit {
            miss.push(format!("{}(exp={})", c.internal_name, c.exported));
        }
    }
    assert!(
        miss.is_empty(),
        "assembled circuit bodies diverge: {miss:?}"
    );
}

#[test]
fn full_assembly_constructor_matches_fork() {
    let ir = moonproof_compact_lift::lift_index_js(&fixture_dir()).expect("lift");
    let fork = fork_ir_json();
    let mut mine = serde_json::to_value(&ir.constructor).unwrap();
    let mut fk = fork["constructor"].clone();
    // Normalize: drop function-uniq + adt-op operand metadata, flatten
    // seq, canonicalize var names — the same execution-equivalence lens.
    typed_project(&mut mine);
    flatten_seq(&mut mine);
    normalize_vars(&mut mine);
    typed_project(&mut fk);
    flatten_seq(&mut fk);
    normalize_vars(&mut fk);
    assert_eq!(
        mine["register-operations"], fk["register-operations"],
        "register-operations"
    );
    assert_eq!(mine["initial-state"], fk["initial-state"], "initial-state");
    assert_eq!(mine["arguments"], fk["arguments"], "arguments");
    assert_eq!(mine["init-ops"], fk["init-ops"], "init-ops");
    assert_eq!(mine["body"], fk["body"], "body");
}

/// Normalize an IR fragment to the execution-equivalence lens the
/// whole-contract gate compares under: drop fork-internal `function-uniq`
/// and adt-op operand metadata, flatten `seq` nesting, canonicalize var
/// names, and settle `default<T>` into the constant it evaluates to.
/// Those accepted divergences are normalized away; everything else must
/// match exactly.
fn norm(v: &mut Value) {
    typed_project(v);
    flatten_seq(v);
    normalize_vars(v);
}

/// Rewrite `default<T>` into the literal it evaluates to, for the types
/// whose default is a fixed constant.
///
/// The fork keeps `default<Bytes<32>>` as a `default` node carrying its
/// type; stock compactc has already folded it to a zero-bytes constant
/// by the time it reaches `index.js`, so the lifter only ever sees the
/// constant. The two evaluate identically — see
/// `moonproof_runtime::ir::interp::default_value_for_descriptor`, where
/// `Bytes<N>` defaults to `N` zero bytes, which is exactly the literal.
///
/// Folding the fork's side down (rather than teaching the lifter to
/// guess a `default` back out of a zero constant) keeps the gate from
/// inventing information: a hand-written all-zero `Bytes<32>` literal is
/// indistinguishable from `default<Bytes<32>>` in the stock emit, and
/// guessing would relabel real literals.
fn settle_defaults(v: &mut Value) {
    match v {
        Value::Object(map) => {
            if map.get("expr") == Some(&Value::String("default".into()))
                && let Some(lit) = default_literal(map.get("type"))
            {
                map.clear();
                map.insert("expr".into(), Value::String("literal".into()));
                map.insert("value".into(), lit);
                return;
            }
            for val in map.values_mut() {
                settle_defaults(val);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(settle_defaults),
        _ => {}
    }
}

/// The literal a `default<T>` folds to, for the types stock compactc
/// folds. `None` leaves the `default` node alone, so an unhandled type
/// still surfaces as a divergence rather than passing silently.
fn default_literal(ty: Option<&Value>) -> Option<Value> {
    let ty = ty?.as_object()?;
    match ty.get("type-name")?.as_str()? {
        "Bytes" => {
            let len = usize::try_from(ty.get("length")?.as_u64()?).ok()?;
            Some(Value::String("00".repeat(len)))
        }
        "Boolean" => Some(Value::Bool(false)),
        _ => None,
    }
}

/// Every differential fixture as `(contract dir, fork cbor)`: the
/// contract dir carries the stock `contract/index.js` and
/// `compiler/contract-info.json`, the cbor is the fork's IR for the same
/// source.
///
/// Each contract under `test-fixtures/contracts` carries both side by
/// side. `foreign_curves` is the runtime-ir corpus's
/// `sources/foreign_curves.compact`, whose fork IR is
/// `extracted_foreign_curves.cbor`; its stock emit under
/// `tests/fixtures/foreign_curves` is refreshed with
/// `compactc --skip-zk <source> <dir>` from the stock toolchain of the
/// same version, keeping `contract/index.js` and
/// `compiler/contract-info.json`.
fn differential_fixtures() -> Vec<(PathBuf, PathBuf)> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../test-fixtures/contracts");
    let mut dirs: Vec<(PathBuf, PathBuf)> = std::fs::read_dir(&root)
        .expect("read contracts dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("contract/index.js").is_file() && p.join("runtime-ir.cbor").is_file())
        .map(|p| {
            let cbor = p.join("runtime-ir.cbor");
            (p, cbor)
        })
        .collect();
    dirs.sort();
    dirs.push((
        manifest.join("tests/fixtures/foreign_curves"),
        manifest.join("../runtime-ir/tests/fixtures/extracted_foreign_curves.cbor"),
    ));
    dirs
}

/// Replace each native call's `function-uniq` with the native the
/// executor dispatches it to, minus that native's own `internal-uniq`.
///
/// The executor (`moonproof_runtime::ir::interp`) picks a native by name,
/// then by `function-uniq` against `internal-uniq`, then by being the only
/// candidate. The uniq values are gensyms the two producers number
/// differently, so comparing them says nothing; comparing what they
/// resolve to proves a lifted call reaches the same native as the fork's
/// — which is what decides `ecAdd` on secp256k1 from `ecAdd` on
/// secp256r1. A call the rule leaves unresolved keeps no `native`, so it
/// only matches another unresolved call.
fn bind_native_calls(ir: &mut Value) {
    fn walk(v: &mut Value, natives: &[Value]) {
        match v {
            Value::Object(map) => {
                if map.get("expr").and_then(Value::as_str) == Some("call") {
                    let function = map.get("function").and_then(Value::as_str);
                    let candidates: Vec<&Value> = natives
                        .iter()
                        .filter(|n| n["name"].as_str() == function)
                        .collect();
                    let uniq = map.get("function-uniq").and_then(Value::as_u64);
                    let only = match candidates.as_slice() {
                        [only] => Some(only),
                        _ => None,
                    };
                    let target = candidates
                        .iter()
                        .find(|n| uniq.is_some() && n["internal-uniq"].as_u64() == uniq)
                        .or(only);
                    if let Some(target) = target {
                        let mut target = (*target).clone();
                        strip_native_uniq(&mut target);
                        map.remove("function-uniq");
                        map.insert("native".into(), target);
                    }
                }
                for val in map.values_mut() {
                    walk(val, natives);
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|x| walk(x, natives)),
            _ => {}
        }
    }
    let natives = ir["natives"].as_array().cloned().unwrap_or_default();
    for k in ["circuits", "constructor"] {
        walk(&mut ir[k], &natives);
    }
}

fn strip_native_uniq(native: &mut Value) {
    if let Value::Object(map) = native {
        map.remove("internal-uniq");
    }
}

/// Every divergence between the lifted IR and the fork cbor for a single
/// contract, under the [`norm`] lens.
fn contract_divergences(dir: &Path, fork_cbor: &Path) -> Vec<String> {
    let ir = moonproof_compact_lift::lift_index_js(dir)
        .unwrap_or_else(|e| panic!("lift {}: {e}", dir.display()));
    let mut lifted = serde_json::to_value(&ir).unwrap();
    let mut fork =
        serde_json::to_value(moonproof_runtime_ir::from_path(fork_cbor).unwrap()).unwrap();
    // Fork IR that predates native `internal-uniq` dispatches a shared
    // name by matching argument values at run time, which no static lens
    // can resolve; there the call sites compare with their uniqs dropped,
    // as for circuit calls.
    let fork_tags_natives = fork["natives"]
        .as_array()
        .is_some_and(|ns| ns.iter().all(|n| n["internal-uniq"].is_u64()));
    if fork_tags_natives {
        bind_native_calls(&mut lifted);
        bind_native_calls(&mut fork);
    }

    let mut miss = Vec::new();
    for k in [
        "schema-version",
        "compiler-version",
        "language-version",
        "runtime-version",
        "ledger",
        "witnesses",
    ] {
        if lifted[k] != fork[k] {
            miss.push(format!("section {k}"));
        }
    }
    // compactc 0.36 names `CompactTypeJubjubScalar` in its emit, so the
    // descriptor table compares exactly.
    if lifted["descriptors"] != fork["descriptors"] {
        miss.push("section descriptors".to_owned());
    }
    // Natives compare order-independently under the lens, without their
    // gensym `internal-uniq` (call sites were bound to what it resolves
    // to above).
    let (mut ln, mut fk_n) = (lifted["natives"].clone(), fork["natives"].clone());
    for n in ln
        .as_array_mut()
        .into_iter()
        .chain(fk_n.as_array_mut())
        .flatten()
    {
        strip_native_uniq(n);
    }
    norm(&mut ln);
    norm(&mut fk_n);
    if ln != fk_n {
        miss.push("natives".to_owned());
    }

    // Each lifted circuit must match a fork circuit of the same
    // internal-name + exported flag.
    let fork_circuits = fork["circuits"].as_array().unwrap();
    let lifted_circuits = lifted["circuits"].as_array().unwrap();
    for c in lifted_circuits {
        let internal_name = c["internal-name"].as_str();
        let exported = c["exported"].as_bool();
        let mut mine = c["body"].clone();
        norm(&mut mine);
        let hit = fork_circuits.iter().any(|fc| {
            fc["internal-name"].as_str() == internal_name
                && fc["exported"].as_bool() == exported
                && {
                    let mut fb = fc["body"].clone();
                    norm(&mut fb);
                    fb == mine
                }
        });
        if !hit {
            miss.push(format!(
                "circuit {}(exp={})",
                internal_name.unwrap_or_default(),
                exported.unwrap_or_default()
            ));
        }
    }
    if lifted_circuits.len() != fork_circuits.len() {
        miss.push(format!(
            "circuit count {} vs fork {}",
            lifted_circuits.len(),
            fork_circuits.len()
        ));
    }

    let (mut mc, mut fc) = (lifted["constructor"].clone(), fork["constructor"].clone());
    norm(&mut mc);
    norm(&mut fc);
    for k in [
        "register-operations",
        "initial-state",
        "arguments",
        "init-ops",
        "body",
    ] {
        if mc[k] != fc[k] {
            miss.push(format!("constructor.{k}"));
        }
    }
    miss
}

/// CI differential gate: for every fixture carrying both the stock
/// `index.js` and the fork's `runtime-ir.cbor`, the lifted IR must equal
/// the fork's (sections + natives + every circuit body + constructor),
/// modulo gensym uniq and seq const-scope nesting. Turns any future
/// compactc emit-shape drift into a red test.
#[test]
fn corpus_full_ir_matches_fork() {
    let fixtures = differential_fixtures();
    assert!(!fixtures.is_empty(), "no differential fixtures found");
    let mut report = String::new();
    for (dir, fork_cbor) in &fixtures {
        let name = dir.file_name().unwrap().to_string_lossy();
        let miss = contract_divergences(dir, fork_cbor);
        if !miss.is_empty() {
            writeln!(report, "\n{name}: {} divergence(s)", miss.len()).unwrap();
            for m in &miss {
                writeln!(report, "    {m}").unwrap();
            }
        }
    }
    assert!(report.is_empty(), "lift diverges from fork:\n{report}");
}

/// Binding-consistency gate: every `var`/`assign` reference in a lifted
/// circuit or constructor body must resolve to either a declared argument
/// name or a local `const` binding — never a stray JS-gensym parameter
/// name (`X_0`). The differential gate alpha-renames before comparing, so
/// it cannot catch an argument-name↔body-ref disagreement *within* the
/// lifted IR; this proves the bodies are bindable, not just structurally
/// faithful to the fork.
#[test]
fn corpus_bodies_are_bindable() {
    let mut unbound: Vec<String> = Vec::new();
    let mut check = |label: String, args: &std::collections::HashSet<String>, body: &Value| {
        let mut locals = std::collections::HashSet::new();
        let mut refs = Vec::new();
        collect_binds_refs(body, &mut locals, &mut refs);
        for r in refs {
            if !args.contains(&r) && !locals.contains(&r) {
                unbound.push(format!("{label}: unbound `{r}` (args={args:?})"));
            }
        }
    };
    for (dir, _) in differential_fixtures() {
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let ir = moonproof_compact_lift::lift_index_js(&dir).expect("lift");
        let cargs = ir
            .constructor
            .arguments
            .iter()
            .map(|a| a.name.clone())
            .collect();
        check(
            format!("{name}/<constructor>"),
            &cargs,
            &serde_json::to_value(&ir.constructor.body).unwrap(),
        );
        for c in &ir.circuits {
            let args = c.arguments.iter().map(|a| a.name.clone()).collect();
            check(
                format!("{name}/{}", c.internal_name),
                &args,
                &serde_json::to_value(&c.body).unwrap(),
            );
        }
    }
    assert!(
        unbound.is_empty(),
        "lifted bodies have unbound parameter refs:\n  {}",
        unbound.join("\n  ")
    );
}

/// Collect local `const` / `const-destructure` binding names and every
/// `var`/`assign` reference name from a serialized body.
fn collect_binds_refs(
    v: &Value,
    locals: &mut std::collections::HashSet<String>,
    refs: &mut Vec<String>,
) {
    match v {
        Value::Object(o) => {
            if let Some(Value::String(n)) = o.get("binding").and_then(|b| b.get("name")) {
                locals.insert(n.clone());
            }
            if let Some(Value::Array(bs)) = o.get("bindings") {
                for b in bs {
                    if let Some(Value::String(n)) = b.get("name") {
                        locals.insert(n.clone());
                    }
                }
            }
            if matches!(
                o.get("expr").and_then(Value::as_str),
                Some("var" | "assign")
            ) && let Some(Value::String(n)) = o.get("name")
            {
                refs.push(n.clone());
            }
            for x in o.values() {
                collect_binds_refs(x, locals, refs);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| collect_binds_refs(x, locals, refs)),
        _ => {}
    }
}
