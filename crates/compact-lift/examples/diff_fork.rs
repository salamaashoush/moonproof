//! Print the first structural difference between the lifted IR and the
//! fork's `runtime-ir.cbor` for one fixture, so a differential-gate
//! failure names a JSON path instead of just a circuit.
//!
//! `cargo run -p moonproof-compact-lift --example diff_fork -- <dir> [circuit]`

use std::path::PathBuf;

use serde_json::Value;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(
        args.next()
            .expect("usage: diff_fork <contract-dir> [circuit]"),
    );
    let only = args.next();

    let ir = moonproof_compact_lift::lift_index_js(&dir).expect("lift");
    let lifted = serde_json::to_value(&ir).unwrap();
    let fork =
        serde_json::to_value(moonproof_runtime_ir::from_path(dir.join("runtime-ir.cbor")).unwrap())
            .unwrap();

    for k in ["descriptors", "natives", "ledger", "witnesses"] {
        if only.is_none() && lifted[k] != fork[k] {
            println!("=== section {k} ===");
            report(&lifted[k], &fork[k], k, &mut 0);
        }
    }

    let empty = Vec::new();
    let fork_circuits = fork["circuits"].as_array().unwrap_or(&empty);
    for c in &ir.circuits {
        if only.as_ref().is_some_and(|want| &c.internal_name != want) {
            continue;
        }
        let Some(fc) = fork_circuits
            .iter()
            .find(|fc| fc["internal-name"].as_str() == Some(c.internal_name.as_str()))
        else {
            continue;
        };
        let mut mine = serde_json::to_value(&c.body).unwrap();
        let mut theirs = fc["body"].clone();
        norm(&mut mine);
        norm(&mut theirs);
        if mine != theirs {
            println!("=== circuit {} ===", c.internal_name);
            report(&mine, &theirs, "body", &mut 0);
        }
    }

    if only.is_none() {
        let mc = serde_json::to_value(&ir.constructor).unwrap();
        let fc = fork["constructor"].clone();
        for k in ["arguments", "body", "register-operations", "init-ops"] {
            if mc[k] != fc[k] {
                println!("=== constructor.{k} ===");
                report(&mc[k], &fc[k], k, &mut 0);
            }
        }
    }
}

/// Walk both trees in parallel and print the first few leaf paths that
/// differ, with each side's value truncated.
fn report(mine: &Value, fork: &Value, path: &str, shown: &mut usize) {
    if *shown >= 6 || mine == fork {
        return;
    }
    match (mine, fork) {
        (Value::Object(a), Value::Object(b)) => {
            for k in a
                .keys()
                .chain(b.keys())
                .collect::<std::collections::BTreeSet<_>>()
            {
                let (av, bv) = (a.get(k), b.get(k));
                #[allow(clippy::single_match_else)]
                match (av, bv) {
                    (Some(x), Some(y)) => report(x, y, &format!("{path}.{k}"), shown),
                    _ => {
                        *shown += 1;
                        println!(
                            "  {path}.{k}\n    lift: {}\n    fork: {}",
                            trunc(av),
                            trunc(bv)
                        );
                    }
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                *shown += 1;
                println!("  {path}[] len lift={} fork={}", a.len(), b.len());
                return;
            }
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                report(x, y, &format!("{path}[{i}]"), shown);
            }
        }
        _ => {
            *shown += 1;
            println!(
                "  {path}\n    lift: {}\n    fork: {}",
                trunc(Some(mine)),
                trunc(Some(fork))
            );
        }
    }
}

/// The differential gate's comparison lens.
fn norm(v: &mut Value) {
    typed_project(v);
    flatten_seq(v);
    normalize_vars(v);
}

fn trunc(v: Option<&Value>) -> String {
    let s = v.map_or("<absent>".to_owned(), std::string::ToString::to_string);
    if s.len() > 220 {
        format!("{}…", &s[..220])
    } else {
        s
    }
}

/// Like `project` but keeps the now-inferred type fields (binding/struct/
/// eq types, `default`, elt-ref index); strips only what the lifter does
/// not reconstruct exactly: `function-uniq` and adt-op operand metadata.
fn typed_project(v: &mut Value) {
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
                typed_project(val);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(typed_project),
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
