//! Thin orchestration over [`moonproof_compactc_runner`] for the
//! CLI's per-`[contracts.*]` invocation. Both `moonproof build` and
//! `moonproof codegen` route through `ensure_outputs` so users get
//! the same "compactc → codegen" cycle from either entry point.

use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;

use anyhow::{Context, Result};
use moonproof_compactc_runner::{
    ensure_runtime_ir_with_options, CompileOptions, CompileOutcome, IrSource,
};
use moonproof_config::paths::{deps_dir, managed_dir};

use crate::config::schema::{ContractSection, ToolchainSection};

/// Resolve the effective [`IrSource`]: an explicit CLI `--ir-source`
/// wins, then `[toolchain] ir_source`, then the default ([`IrSource::Auto`]).
pub fn resolve_ir_source(
    arg: Option<IrSource>,
    toolchain: Option<&ToolchainSection>,
) -> Result<IrSource> {
    if let Some(src) = arg {
        return Ok(src);
    }
    match toolchain.and_then(|t| t.ir_source.as_deref()) {
        Some(s) => IrSource::from_str(s).map_err(|e| anyhow::anyhow!("[toolchain] ir_source: {e}")),
        None => Ok(IrSource::default()),
    }
}

/// Ensure compactc has produced fresh artifacts for every requested
/// contract, using `ir_source` to pick the fork-compile vs lift strategy.
/// Returns `(fresh_compiles, up_to_date_count)`.
pub fn ensure_outputs(
    project_root: &Path,
    contracts: &BTreeMap<String, ContractSection>,
    contract_filter: Option<&str>,
    ir_source: IrSource,
) -> Result<(usize, usize)> {
    let mut compiled = 0usize;
    let mut up_to_date_count = 0usize;
    let mut compile_opts = CompileOptions::default();
    let project_deps = deps_dir(project_root);
    if project_deps.is_dir() {
        compile_opts.compact_paths.push(project_deps);
    }
    for (name, section) in contracts {
        if let Some(want) = contract_filter {
            if want != name {
                continue;
            }
        }
        let source_rel = section
            .source
            .clone()
            .unwrap_or_else(|| format!("contracts/{name}.compact"));
        let source = project_root.join(&source_rel);
        let out_dir = section
            .output_dir
            .as_ref()
            .map_or_else(|| managed_dir(project_root, name), |d| project_root.join(d));
        match ensure_runtime_ir_with_options(&out_dir, &source, ir_source, &compile_opts)
            .with_context(|| format!("compactc step failed for `{name}`"))?
        {
            CompileOutcome::Compiled => compiled += 1,
            CompileOutcome::UpToDate => up_to_date_count += 1,
            CompileOutcome::NoSource => {
                // contract ships pre-compiled artifacts only — skip
            }
        }
    }
    Ok((compiled, up_to_date_count))
}
