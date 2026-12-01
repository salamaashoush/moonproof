//! `moonproof audit` — static IR taint and privacy auditor for Compact
//! contracts.
//!
//! Analyzes compiled [`RuntimeIr`] (either from `runtime-ir.cbor` emitted by
//! the fork or lifted in-memory from stock `contract/index.js` via
//! `moonproof-compact-lift`) and emits human, JSON, or SARIF 2.1.0 diagnostics.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{bail, Context, Result};
use moonproof_compactc_runner::IrSource;
use moonproof_config::schema::ContractSection;
use moonproof_contracts::audit::{
    audit_ir, format_human, format_json, format_sarif, ContractAuditReport, Severity,
    StaticAuditOptions,
};
use moonproof_runtime_ir::ir::RuntimeIr;

use crate::cli::{AuditArgs, AuditFailOn, AuditFormat};
use crate::commands::deploy;
use crate::config::resolver::resolve;

pub fn run(args: &AuditArgs) -> Result<()> {
    let mut reports = Vec::new();

    if let Some(dir) = &args.dir {
        let name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("contract")
            .to_owned();
        let opts = StaticAuditOptions {
            taint_args: args.taint_args,
            allow: args.allow.clone(),
        };
        let ir = load_ir_for_audit(dir, args.ir_source)
            .with_context(|| format!("loading IR from {}", dir.display()))?;
        reports.push(audit_ir(&name, &ir, &opts));
        return emit_and_gate(args, None, &reports);
    }

    let cfg = resolve()?;
    let project_root = cfg.project_root()?;
    let audit_cfg = cfg.merged.audit.as_ref();

    let mut allow = audit_cfg.map_or_default(|a| a.allow.clone());
    allow.extend(args.allow.iter().cloned());

    let taint_args = args.taint_args || audit_cfg.and_then(|a| a.taint_args).unwrap_or(false);
    let opts = StaticAuditOptions { taint_args, allow };

    let targets = select_contracts(&cfg.merged.contracts, &args.contracts)?;
    if targets.is_empty() {
        bail!(
            "no contracts declared in [contracts.*] of moonproof.toml \
             (pass `--dir <managed/contract>` to audit a standalone contract directory)"
        );
    }

    let effective_ir_source = args.ir_source.or_else(|| {
        cfg.merged
            .toolchain
            .as_ref()
            .and_then(|t| t.ir_source.as_deref())
            .and_then(|s| s.parse::<IrSource>().ok())
    });

    for (name, section) in &targets {
        let contract_dir = deploy::contract_output_dir(&project_root, name, section);
        if !contract_dir.exists() {
            bail!(
                "contract output dir not found at {} — run `moonproof build` first",
                contract_dir.display()
            );
        }
        let ir = load_ir_for_audit(&contract_dir, effective_ir_source)
            .with_context(|| format!("loading IR for `{name}` from {}", contract_dir.display()))?;
        reports.push(audit_ir(name, &ir, &opts));
    }

    let config_fail_on = audit_cfg.and_then(|a| a.fail_on.as_deref());
    emit_and_gate(args, config_fail_on, &reports)
}

pub(crate) fn load_ir_for_audit(path: &Path, ir_source: Option<IrSource>) -> Result<RuntimeIr> {
    if path.is_file() {
        return moonproof_runtime_ir::from_path(path)
            .with_context(|| format!("reading {}", path.display()));
    }
    if ir_source == Some(IrSource::Lift) {
        return moonproof_compact_lift::lift_index_js(path)
            .with_context(|| format!("lifting stock contract at {}", path.display()));
    }
    let root_cbor = path.join("runtime-ir.cbor");
    if root_cbor.is_file() {
        return moonproof_runtime_ir::from_path(&root_cbor)
            .with_context(|| format!("reading {}", root_cbor.display()));
    }
    let compiler_cbor = path.join("compiler").join("runtime-ir.cbor");
    if compiler_cbor.is_file() {
        return moonproof_runtime_ir::from_path(&compiler_cbor)
            .with_context(|| format!("reading {}", compiler_cbor.display()));
    }
    if path.join("contract").join("index.js").is_file()
        || path.join("contract").join("index.cjs").is_file()
    {
        return moonproof_compact_lift::lift_index_js(path)
            .with_context(|| format!("lifting stock contract at {}", path.display()));
    }
    bail!(
        "no `runtime-ir.cbor` or `contract/index.js` found under {}",
        path.display()
    );
}

fn select_contracts(
    declared: &BTreeMap<String, ContractSection>,
    requested: &[String],
) -> Result<Vec<(String, ContractSection)>> {
    if requested.is_empty() {
        return Ok(declared
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect());
    }
    let mut out = Vec::with_capacity(requested.len());
    for name in requested {
        let Some(section) = declared.get(name) else {
            let known: Vec<&str> = declared.keys().map(String::as_str).collect();
            bail!(
                "unknown contract `{name}` in moonproof.toml (declared: {})",
                if known.is_empty() {
                    "(none)".to_owned()
                } else {
                    known.join(", ")
                }
            );
        };
        out.push((name.clone(), section.clone()));
    }
    Ok(out)
}

fn resolve_fail_threshold(
    cli_fail_on: Option<AuditFailOn>,
    config_fail_on: Option<&str>,
) -> Result<Option<Severity>> {
    if let Some(flag) = cli_fail_on {
        return Ok(match flag {
            AuditFailOn::High => Some(Severity::High),
            AuditFailOn::Medium => Some(Severity::Medium),
            AuditFailOn::Low => Some(Severity::Low),
            AuditFailOn::None => None,
        });
    }
    if let Some(raw) = config_fail_on {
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

fn emit_and_gate(
    args: &AuditArgs,
    config_fail_on: Option<&str>,
    reports: &[ContractAuditReport],
) -> Result<()> {
    let format = if crate::output::is_json(false) {
        AuditFormat::Json
    } else {
        args.format
    };

    let rendered = match format {
        AuditFormat::Human => format_human(reports),
        AuditFormat::Json => serde_json::to_string_pretty(&format_json(reports))?,
        AuditFormat::Sarif => serde_json::to_string_pretty(&format_sarif(reports))?,
    };

    if let Some(out_path) = &args.out {
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(out_path, &rendered)
            .with_context(|| format!("writing {}", out_path.display()))?;
    }

    if format == AuditFormat::Human {
        print!("{}", crate::output::colorize_audit_human(&rendered));
        if let Some(out_path) = &args.out {
            crate::output::success(&format!(
                "wrote audit report to {}",
                crate::output::style::path(&out_path.display().to_string())
            ));
        }
    } else {
        println!("{rendered}");
    }

    if let Some(threshold) = resolve_fail_threshold(args.fail_on, config_fail_on)? {
        let failing: usize = reports.iter().map(|r| r.count_at_least(threshold)).sum();
        if failing > 0 {
            bail!(
                "privacy audit failed: {failing} finding(s) at or above `{threshold}` severity \
                 (suppress intentional disclosures in `[audit] allow` or pass `--fail-on none`)"
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fail_threshold_resolution_prefers_cli_over_config() {
        assert_eq!(
            resolve_fail_threshold(None, None).unwrap(),
            Some(Severity::High)
        );
        assert_eq!(
            resolve_fail_threshold(None, Some("medium")).unwrap(),
            Some(Severity::Medium)
        );
        assert_eq!(resolve_fail_threshold(None, Some("none")).unwrap(), None);
        assert_eq!(
            resolve_fail_threshold(Some(AuditFailOn::Low), Some("none")).unwrap(),
            Some(Severity::Low)
        );
        assert_eq!(
            resolve_fail_threshold(Some(AuditFailOn::None), Some("high")).unwrap(),
            None
        );
    }

    #[test]
    fn loads_and_audits_real_fixture_directory() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../test-fixtures/contracts/vault");
        let ir = load_ir_for_audit(&dir, None).expect("vault fixture loads");
        let report = audit_ir("vault", &ir, &StaticAuditOptions::default());
        assert!(report.circuits_analyzed > 0);
    }
}
