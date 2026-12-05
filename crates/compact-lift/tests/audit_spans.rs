//! A lifted contract says where its ledger operations and returns are in
//! the Compact source, read from compactc's source map, and a privacy
//! finding is reported there rather than at its circuit.

use std::path::{Path, PathBuf};

use moonproof_ir::ir::{Expression, SourceSpan, Statement};
use moonproof_privacy_audit::{SinkKind, StaticAuditOptions, audit_ir};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../test-fixtures/contracts")
        .join(name)
}

/// The 1-based line and column of `needle` in the fixture's source.
fn position(name: &str, needle: &str) -> (u32, u32) {
    let source = std::fs::read_to_string(fixture(name).join(format!("{name}.compact"))).unwrap();
    let (line, text) = source
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains(needle))
        .unwrap_or_else(|| panic!("{needle} is not in {name}.compact"));
    let col = text.find(needle).unwrap();
    (
        u32::try_from(line + 1).unwrap(),
        u32::try_from(col + 1).unwrap(),
    )
}

fn at(span: Option<&SourceSpan>) -> Option<(&str, u32, u32)> {
    span.map(|s| (s.file.as_deref().unwrap_or(""), s.start_line, s.start_col))
}

fn ledger_op_spans(stmt: &Statement, out: &mut Vec<Option<SourceSpan>>) {
    match stmt {
        Statement::Seq { items } => items.iter().for_each(|s| ledger_op_spans(s, out)),
        Statement::If { then, r#else, .. } => {
            ledger_op_spans(then, out);
            if let Some(e) = r#else {
                ledger_op_spans(e, out);
            }
        }
        Statement::Expr {
            value: Expression::AdtOp(inv),
        }
        | Statement::Const {
            value: Expression::AdtOp(inv),
            ..
        } => out.push(inv.span.as_deref().cloned()),
        _ => {}
    }
}

#[test]
fn a_ledger_operation_is_placed_at_its_statement() {
    let ir = moonproof_compact_lift::lift_index_js(&fixture("counter")).unwrap();
    let increment = ir.circuits.iter().find(|c| c.name == "increment").unwrap();
    let mut spans = Vec::new();
    ledger_op_spans(&increment.body, &mut spans);
    let (line, col) = position("counter", "round.increment(1)");
    assert_eq!(spans.len(), 1);
    assert_eq!(at(spans[0].as_ref()), Some(("counter.compact", line, col)));
}

#[test]
fn a_returned_witness_is_reported_at_its_disclosure() {
    let ir = moonproof_compact_lift::lift_index_js(&fixture("registry")).unwrap();
    let report = audit_ir("registry", &ir, &StaticAuditOptions::default());
    let leak = report
        .findings
        .iter()
        .find(|f| f.rule_id == "MP001" && f.sink == SinkKind::CircuitReturn)
        .expect("the returned witness is a finding");
    let (line, col) = position("registry", "observed);");
    assert_eq!(
        at(leak.span.as_ref()),
        Some(("registry.compact", line, col))
    );
    assert_eq!(leak.source_file.as_deref(), Some("registry.compact"));
}

#[test]
fn the_circuit_and_its_return_are_in_the_debug_info() {
    let ir = moonproof_compact_lift::lift_index_js(&fixture("registry")).unwrap();
    let debug = ir
        .debug_info
        .expect("a lift with a source map places the contract");
    assert_eq!(debug.sources, ["registry.compact"]);
    assert_eq!(
        at(debug.circuit_spans.get("incrementBy")),
        Some((
            "registry.compact",
            position("registry", "export circuit incrementBy").0,
            1
        ))
    );
    assert_eq!(
        at(debug.return_spans.get("incrementBy")).map(|(_, line, _)| line),
        Some(position("registry", "return disclose").0)
    );
}

#[test]
fn an_unconstrained_witness_is_reported_at_its_call() {
    let ir = moonproof_compact_lift::lift_index_js(&fixture("registry")).unwrap();
    let report = audit_ir("registry", &ir, &StaticAuditOptions::default());
    let unconstrained = report
        .findings
        .iter()
        .find(|f| f.rule_id == "MP005")
        .expect("localCount is never asserted");
    assert_eq!(
        at(unconstrained.span.as_ref()).map(|(file, line, _)| (file, line)),
        Some(("registry.compact", position("registry", "localCount();").0))
    );
}

fn contract_call_lines(stmt: &Statement, out: &mut Vec<Option<u32>>) {
    match stmt {
        Statement::Seq { items } => items.iter().for_each(|s| contract_call_lines(s, out)),
        Statement::Expr {
            value: Expression::ContractCall { span, .. },
        }
        | Statement::Const {
            value: Expression::ContractCall { span, .. },
            ..
        } => out.push(span.as_ref().map(|s| s.start_line)),
        _ => {}
    }
}

#[test]
fn each_cross_contract_call_is_placed_at_its_own_statement() {
    let ir = moonproof_compact_lift::lift_index_js(&fixture("adder_caller")).unwrap();
    let twice = ir.circuits.iter().find(|c| c.name == "addTwice").unwrap();
    let mut lines = Vec::new();
    contract_call_lines(&twice.body, &mut lines);
    let first = position("adder_caller", "  adder.add(disclose(value));").0;
    assert_eq!(lines, [Some(first), Some(first + 1)]);
}
