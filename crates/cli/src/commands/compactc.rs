//! Thin orchestration over [`moonproof_compactc_runner`] for the
//! CLI's per-`[contracts.*]` invocation. Both `moonproof build` and
//! `moonproof codegen` route through `ensure_outputs` so users get
//! the same "compactc → codegen" cycle from either entry point.

use std::path::Path;

use anyhow::{Context, Result};
use moonproof_compactc_runner::{ensure_mpir_with_options, CompileOptions, CompileOutcome};
use moonproof_config::paths::{deps_dir, managed_dir};

use crate::config::resolver::ResolvedConfig;

/// Ensure compactc has produced fresh artifacts, lifted into
/// `contract.mpir`, for every requested contract, with the project's
/// compactc (installed first when missing). `skip_zk` compiles without
/// proving keys.
/// Returns `(fresh_compiles, up_to_date_count)`.
pub fn ensure_outputs(
    cfg: &ResolvedConfig,
    project_root: &Path,
    contract_filter: Option<&str>,
    skip_zk: bool,
) -> Result<(usize, usize)> {
    let contracts = &cfg.merged.contracts;
    let mut compiled = 0usize;
    let mut up_to_date_count = 0usize;
    let pin = cfg
        .merged
        .toolchain
        .as_ref()
        .and_then(|t| t.compactc.as_deref());
    let mut compile_opts = CompileOptions {
        skip_zk,
        compactc: Some(crate::toolchain::ensure_compactc(pin)?),
        ..CompileOptions::default()
    };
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
        match ensure_mpir_with_options(&out_dir, &source, &compile_opts)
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
