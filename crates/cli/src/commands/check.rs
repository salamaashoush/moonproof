//! `moonproof check` — fast single-command project health and CI gate.
//!
//! Runs three offline checks in sequence:
//! 1. Config schema & semantic validation (`moonproof.toml` via `Config::validate`).
//! 2. Contract dependency graph & artifact verification (`[contracts.*]`).
//! 3. Static IR privacy auditing (`moonproof_contracts::audit::audit_ir`) on
//!    every compiled contract, respecting `[audit]` allowlists and `--fail-on`.

use anyhow::{Context, Result};
use moonproof_config::contracts_graph;
use moonproof_contracts::audit::{
    audit_ir, format_human, ContractAuditReport, Severity, StaticAuditOptions,
};

use crate::cli::{AuditFailOn, CheckArgs};
use crate::commands::{audit, deploy};
use crate::config::resolver::resolve;
use crate::output;

pub fn run(args: &CheckArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    // 1. Semantic config validation.
    let config_errors = cfg.merged.validate().err().unwrap_or_default();

    // 2. Contract dependency graph & topological order check.
    let mut graph_errors = Vec::new();
    let mut ordered_contracts = Vec::new();
    if !cfg.merged.contracts.is_empty() {
        match contracts_graph::topological_order(&cfg.merged) {
            Ok(order) => ordered_contracts = order,
            Err(e) => graph_errors.push(format!("{e:#}")),
        }
    }

    // 3. Static IR privacy audit on every built contract.
    let audit_cfg = cfg.merged.audit.as_ref();
    let opts = StaticAuditOptions {
        taint_args: args.taint_args || audit_cfg.and_then(|a| a.taint_args).unwrap_or(false),
        allow: audit_cfg.map_or_default(|a| a.allow.clone()),
    };

    let mut missing_artifacts = Vec::new();
    let mut audit_reports: Vec<ContractAuditReport> = Vec::new();
    if !args.no_audit {
        for name in &ordered_contracts {
            if let Some(section) = cfg.merged.contracts.get(name) {
                let dir = deploy::contract_output_dir(&project_root, name, section);
                if !dir.exists() {
                    missing_artifacts.push(format!(
                        "{name} (expected compiled output at {}; run `moonproof build`)",
                        dir.display()
                    ));
                    continue;
                }
                let ir = audit::load_ir_for_audit(&dir, None)
                    .with_context(|| format!("loading IR for `{name}`"))?;
                audit_reports.push(audit_ir(name, &ir, &opts));
            }
        }
    }

    let threshold = resolve_threshold(args.fail_on, audit_cfg.and_then(|a| a.fail_on.as_deref()))?;
    let failing_findings: usize = match threshold {
        Some(min) => audit_reports.iter().map(|r| r.count_at_least(min)).sum(),
        None => 0,
    };

    let ok = config_errors.is_empty()
        && graph_errors.is_empty()
        && missing_artifacts.is_empty()
        && failing_findings == 0;

    if output::is_json(false) {
        output::print_json(&serde_json::json!({
            "ok": ok,
            "config_errors": config_errors,
            "graph_errors": graph_errors,
            "missing_artifacts": missing_artifacts,
            "audit": audit_reports,
            "failing_findings": failing_findings,
        }))?;
    } else {
        if config_errors.is_empty() {
            output::success("config valid");
        } else {
            for err in &config_errors {
                output::fail(&format!("{} {err}", output::err_style::bold("config:")));
            }
        }
        if graph_errors.is_empty() {
            output::success(&format!(
                "contract graph valid ({} contract(s))",
                output::style::bold(&ordered_contracts.len().to_string())
            ));
        } else {
            for err in &graph_errors {
                output::fail(&format!("{} {err}", output::err_style::bold("graph:")));
            }
        }
        for missing in &missing_artifacts {
            output::warn(&format!(
                "{} {missing}",
                output::err_style::bold("missing:")
            ));
        }
        if !audit_reports.is_empty() {
            println!();
            print!(
                "{}",
                output::colorize_audit_human(&format_human(&audit_reports))
            );
        }
    }

    if !ok {
        std::process::exit(1);
    }
    Ok(())
}

fn resolve_threshold(cli: Option<AuditFailOn>, config: Option<&str>) -> Result<Option<Severity>> {
    if let Some(flag) = cli {
        return Ok(match flag {
            AuditFailOn::High => Some(Severity::High),
            AuditFailOn::Medium => Some(Severity::Medium),
            AuditFailOn::Low => Some(Severity::Low),
            AuditFailOn::None => None,
        });
    }
    if let Some(raw) = config {
        return match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Ok(None),
            other => Ok(Some(
                other
                    .parse::<Severity>()
                    .map_err(|e| anyhow::anyhow!("[audit] fail_on: {e}"))?,
            )),
        };
    }
    Ok(Some(Severity::High))
}
