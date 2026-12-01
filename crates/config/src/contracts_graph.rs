//! Validation + topological ordering over the `[contracts.<name>]`
//! table in `moonproof.toml`.
//!
//! Lives next to the schema (cli config) because the source data is
//! the cli's [`super::schema::Config`]. codegen-core consumes the
//! per-contract IR; this layer answers cross-contract questions like
//! "which order should these be deployed?" and "does every
//! `depends_on` resolve to a sibling?".

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use moonproof_codegen_core::CodegenError;
use sha2::{Digest, Sha256};

use super::schema::Config;

/// Result alias scoped to graph operations — same error enum codegen
/// already exposes, so cli surfaces a single type.
pub type Result<T> = std::result::Result<T, CodegenError>;

/// Validate the contract graph in `cfg`:
/// - every `depends_on` resolves to a sibling `[contracts.<name>]`;
/// - the dep graph is acyclic;
/// - every contract's `output_dir` (resolved against `project_root`)
///   exists if declared, otherwise the default `managed/<name>`
///   directory is checked;
/// - every set `runtime_ir_sha256` matches the on-disk
///   `runtime-ir.cbor` bytes.
pub fn validate(cfg: &Config, project_root: &Path) -> Result<()> {
    for (name, c) in &cfg.contracts {
        for dep in &c.depends_on {
            if !cfg.contracts.contains_key(dep) {
                return Err(CodegenError::ContractUnknownDependency {
                    from: name.clone(),
                    contract: dep.clone(),
                });
            }
        }
        let out = output_dir(cfg, name, project_root);
        if !out.exists() {
            return Err(CodegenError::ContractMissingOutputDir {
                contract: name.clone(),
                dir: out,
            });
        }
        if let Some(declared) = &c.runtime_ir_sha256 {
            let nested = out.join("compiler").join("runtime-ir.cbor");
            let flat = out.join("runtime-ir.cbor");
            let target = if nested.exists() {
                nested
            } else if flat.exists() {
                flat
            } else {
                return Err(CodegenError::NoRuntimeIr(out));
            };
            let computed = hash_file(&target)?;
            if !computed.eq_ignore_ascii_case(declared) {
                return Err(CodegenError::ManifestDigestMismatch(Box::new(
                    moonproof_codegen_core::error::ManifestDigestMismatchInfo {
                        circuit: format!("{name}/runtime-ir"),
                        kind: "runtime-ir",
                        declared: declared.clone(),
                        computed,
                        path: target,
                    },
                )));
            }
        }
    }
    let _ = topological_order(cfg)?;
    Ok(())
}

/// Topologically sort contracts so deps come before dependents.
/// Errors with [`CodegenError::ContractDependencyCycle`] on a cycle.
pub fn topological_order(cfg: &Config) -> Result<Vec<String>> {
    let mut indeg: BTreeMap<String, usize> = cfg
        .contracts
        .iter()
        .map(|(name, c)| {
            let n = c
                .depends_on
                .iter()
                .filter(|d| cfg.contracts.contains_key(*d))
                .count();
            (name.clone(), n)
        })
        .collect();

    let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, c) in &cfg.contracts {
        for dep in &c.depends_on {
            if cfg.contracts.contains_key(dep) {
                adj.entry(dep.clone()).or_default().push(name.clone());
            }
        }
    }

    let mut queue: Vec<String> = indeg
        .iter()
        .filter(|(_, &n)| n == 0)
        .map(|(k, _)| k.clone())
        .collect();
    queue.sort();
    let mut out: Vec<String> = Vec::with_capacity(cfg.contracts.len());
    while let Some(n) = queue.pop() {
        out.push(n.clone());
        if let Some(deps) = adj.get(&n) {
            let mut newly_ready: Vec<String> = Vec::new();
            for d in deps {
                let entry = indeg.get_mut(d).unwrap();
                *entry -= 1;
                if *entry == 0 {
                    newly_ready.push(d.clone());
                }
            }
            newly_ready.sort();
            queue.extend(newly_ready);
        }
    }

    if out.len() != cfg.contracts.len() {
        let chain: Vec<String> = indeg
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(k, _)| k)
            .collect();
        return Err(CodegenError::ContractDependencyCycle { chain });
    }
    Ok(out)
}

/// Names of contracts that transitively depend on `name`. Useful for
/// invalidation: if `token`'s `runtime-ir.cbor` changes, every
/// dependent needs a rehash.
pub fn dependents_of(cfg: &Config, name: &str) -> Vec<String> {
    let mut out: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut stack: Vec<String> = vec![name.to_owned()];
    while let Some(curr) = stack.pop() {
        for (n, c) in &cfg.contracts {
            if c.depends_on.iter().any(|d| d == &curr) && out.insert(n.clone()) {
                stack.push(n.clone());
            }
        }
    }
    out.into_iter().collect()
}

/// Resolve a contract's output directory the same way `moonproof
/// build` does: explicit `output_dir` if set, otherwise
/// `managed/<name>` under `project_root` (matching midnight's
/// canonical layout — see `crate::paths::managed_dir`).
pub fn output_dir(cfg: &Config, name: &str, project_root: &Path) -> PathBuf {
    let entry = cfg.contracts.get(name);
    let raw = entry
        .and_then(|e| e.output_dir.as_deref())
        .map(PathBuf::from);
    match raw {
        Some(raw) if raw.is_absolute() => raw,
        Some(raw) => project_root.join(raw),
        None => crate::paths::managed_dir(project_root, name),
    }
}

fn hash_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|source| CodegenError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ContractSection;
    use std::collections::BTreeMap;
    use std::io::Write;
    use tempfile::TempDir;

    fn cfg_with(contracts: BTreeMap<String, ContractSection>) -> Config {
        Config {
            contracts,
            ..Config::default()
        }
    }

    fn touch(root: &Path, rel: &str) {
        let abs = root.join(rel);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::File::create(abs).unwrap();
    }

    fn write_bytes(root: &Path, rel: &str, bytes: &[u8]) {
        let abs = root.join(rel);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        let mut f = std::fs::File::create(&abs).unwrap();
        f.write_all(bytes).unwrap();
    }

    #[test]
    fn topological_order_respects_dependencies() {
        let mut contracts = BTreeMap::new();
        contracts.insert("token".into(), ContractSection::default());
        contracts.insert(
            "market".into(),
            ContractSection {
                depends_on: vec!["token".into()],
                ..Default::default()
            },
        );
        contracts.insert(
            "router".into(),
            ContractSection {
                depends_on: vec!["token".into(), "market".into()],
                ..Default::default()
            },
        );
        let cfg = cfg_with(contracts);
        let order = topological_order(&cfg).unwrap();
        let token_idx = order.iter().position(|n| n == "token").unwrap();
        let market_idx = order.iter().position(|n| n == "market").unwrap();
        let router_idx = order.iter().position(|n| n == "router").unwrap();
        assert!(token_idx < market_idx);
        assert!(market_idx < router_idx);
    }

    #[test]
    fn topological_order_detects_cycle() {
        let mut contracts = BTreeMap::new();
        contracts.insert(
            "a".into(),
            ContractSection {
                depends_on: vec!["b".into()],
                ..Default::default()
            },
        );
        contracts.insert(
            "b".into(),
            ContractSection {
                depends_on: vec!["a".into()],
                ..Default::default()
            },
        );
        let cfg = cfg_with(contracts);
        let err = topological_order(&cfg).unwrap_err();
        assert!(
            matches!(err, CodegenError::ContractDependencyCycle { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn validate_catches_unknown_dependency() {
        let mut contracts = BTreeMap::new();
        contracts.insert(
            "market".into(),
            ContractSection {
                depends_on: vec!["ghost".into()],
                ..Default::default()
            },
        );
        let cfg = cfg_with(contracts);
        let tmp = TempDir::new().unwrap();
        let err = validate(&cfg, tmp.path()).unwrap_err();
        assert!(
            matches!(err, CodegenError::ContractUnknownDependency { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn validate_catches_missing_output_dir() {
        let mut contracts = BTreeMap::new();
        contracts.insert("token".into(), ContractSection::default());
        let cfg = cfg_with(contracts);
        let tmp = TempDir::new().unwrap();
        let err = validate(&cfg, tmp.path()).unwrap_err();
        assert!(
            matches!(err, CodegenError::ContractMissingOutputDir { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn validate_catches_runtime_ir_digest_mismatch() {
        let tmp = TempDir::new().unwrap();
        write_bytes(tmp.path(), "managed/token/runtime-ir.cbor", b"real");
        let mut contracts = BTreeMap::new();
        contracts.insert(
            "token".into(),
            ContractSection {
                runtime_ir_sha256: Some("0".repeat(64)),
                ..Default::default()
            },
        );
        let cfg = cfg_with(contracts);
        let err = validate(&cfg, tmp.path()).unwrap_err();
        assert!(
            matches!(err, CodegenError::ManifestDigestMismatch { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn validate_passes_when_all_artifacts_present() {
        let tmp = TempDir::new().unwrap();
        touch(tmp.path(), "managed/token/runtime-ir.cbor");
        touch(tmp.path(), "managed/market/runtime-ir.cbor");
        let mut contracts = BTreeMap::new();
        contracts.insert("token".into(), ContractSection::default());
        contracts.insert(
            "market".into(),
            ContractSection {
                depends_on: vec!["token".into()],
                ..Default::default()
            },
        );
        let cfg = cfg_with(contracts);
        validate(&cfg, tmp.path()).unwrap();
    }

    #[test]
    fn dependents_of_walks_transitive_chain() {
        let mut contracts = BTreeMap::new();
        contracts.insert("token".into(), ContractSection::default());
        contracts.insert(
            "market".into(),
            ContractSection {
                depends_on: vec!["token".into()],
                ..Default::default()
            },
        );
        contracts.insert(
            "router".into(),
            ContractSection {
                depends_on: vec!["market".into()],
                ..Default::default()
            },
        );
        let cfg = cfg_with(contracts);
        let mut deps = dependents_of(&cfg, "token");
        deps.sort();
        assert_eq!(deps, vec!["market".to_owned(), "router".to_owned()]);
    }

    #[test]
    fn output_dir_defaults_to_managed_name() {
        let mut contracts = BTreeMap::new();
        contracts.insert("token".into(), ContractSection::default());
        let cfg = cfg_with(contracts);
        let dir = output_dir(&cfg, "token", Path::new("/proj"));
        assert_eq!(dir, PathBuf::from("/proj/managed/token"));
    }

    #[test]
    fn output_dir_honours_explicit_relative_path() {
        let mut contracts = BTreeMap::new();
        contracts.insert(
            "token".into(),
            ContractSection {
                output_dir: Some("artifacts/token".into()),
                ..Default::default()
            },
        );
        let cfg = cfg_with(contracts);
        let dir = output_dir(&cfg, "token", Path::new("/proj"));
        assert_eq!(dir, PathBuf::from("/proj/artifacts/token"));
    }
}
