//! Thin orchestration over [`moonproof_compactc_runner`] for the
//! CLI's per-`[contracts.*]` invocation. Both `moonproof build` and
//! `moonproof codegen` route through `ensure_outputs` so users get
//! the same "compactc → codegen" cycle from either entry point.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use moonproof_compactc_runner::{compile_if_stale, CompileOutcome};
use moonproof_config::paths::managed_dir;

use crate::config::schema::ContractSection;

/// Ensure compactc has produced fresh artifacts for every requested
/// contract. Returns `(fresh_compiles, up_to_date_count)`.
pub fn ensure_outputs(
    project_root: &Path,
    contracts: &BTreeMap<String, ContractSection>,
    contract_filter: Option<&str>,
) -> Result<(usize, usize)> {
    let mut compiled = 0usize;
    let mut up_to_date_count = 0usize;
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
        let out_dir = section.output_dir.as_ref().map_or_else(
            || managed_dir(project_root, name),
            |d| project_root.join(d),
        );
        match compile_if_stale(&source, &out_dir)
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
