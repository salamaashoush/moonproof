//! Per-network deployment cache + journal.
//!
//! On-disk shape: `<project_root>/.moonproof/deployments/<network>.toml`.
//! Two top-level tables:
//!
//! - `[contracts.<name>]` — the latest **successful** deployment for
//!   each contract (`address`, `tx_hash`, IR + manifest hashes).
//!   Read by `moonproof contract list / read / verify` and by
//!   REPL helpers (`contracts.deployed(name)`).
//!
//! - `[journal.<name>]` — per-contract attempt log. State machine:
//!   `planned → in-flight → {completed, failed}`. Used by
//!   `moonproof deploy --resume` to skip completed contracts and
//!   retry / reconcile failed / mid-flight ones.
//!
//! Shared between every surface that touches the cache:
//! - CLI (`moonproof deploy / contract list / contract read /
//!   verify`).
//! - REPL (the `deploy()` host fn writes the same entry shape so
//!   `moonproof contract list` sees REPL-deployed contracts).
//! - Native + `UniFFI` bindings (when they grow deploy paths).
//!
//! Never duplicate the cache layout in another crate — extend this
//! module instead. The file format is the canonical contract.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Top-level shape on disk. `contracts` carries the latest
/// successful deployment per contract; `journal` carries the
/// attempt log used by `--resume` reconciliation.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct DeploymentCache {
    #[serde(default)]
    pub contracts: BTreeMap<String, DeploymentEntry>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub journal: BTreeMap<String, JournalEntry>,
}

/// One contract's last-known successful on-chain location +
/// build-artifact identity. `mpir_hash` and `manifest_hash`
/// gate `verify` and `--resume` reconciliation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeploymentEntry {
    pub address: String,
    pub tx_hash: String,
    #[serde(alias = "runtime_ir_hash")]
    pub mpir_hash: String,
    pub manifest_hash: String,
}

/// Journal state for a single contract's deploy attempt. Drives
/// `moonproof deploy --resume`'s skip / retry / reconcile decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JournalState {
    /// `--plan` ran; nothing submitted.
    Planned,
    /// Submission started; not yet observed completing or failing.
    /// A process killed mid-submit leaves this state behind for
    /// `--resume` to retry.
    InFlight,
    /// Deploy reached the requested wait stage (in-block / finalized).
    Completed,
    /// Deploy raised an error. `last_error` carries the message.
    Failed,
}

/// Per-attempt journal entry. Persisted on every state transition
/// so a `kill -9` mid-deploy still leaves a usable trail.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalEntry {
    pub state: JournalState,
    /// sha256 hex of the deploy's typed plan (network + `ir_hash` +
    /// `manifest_hash` + serialized constructor args). Lets `--resume`
    /// reconcile a saved attempt against a fresh build: matching plan
    /// hashes mean retry is safe; divergence means the user changed
    /// inputs and needs to confirm with `--force`.
    pub plan_hash: String,
    /// RFC3339 timestamp the first attempt began.
    pub started_at: String,
    /// RFC3339 timestamp the last attempt ended (success or fail).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// Number of retry loops consumed (dust-accrual race etc).
    #[serde(default)]
    pub retry_count: u32,
    /// Last step the attempt reached. Human-readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_step: Option<String>,
    /// Last error message when `state = "failed"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// Resolve the on-disk cache path for `(project_root, network_name)`.
#[must_use]
pub fn deployment_cache_path(project_root: &Path, network_name: &str) -> PathBuf {
    project_root
        .join(".moonproof/deployments")
        .join(format!("{network_name}.toml"))
}

/// Read the cache TOML at `path`. Missing file → empty cache (not
/// an error).
pub fn read_cache(path: &Path) -> Result<DeploymentCache> {
    if !path.exists() {
        return Ok(DeploymentCache::default());
    }
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let cache: DeploymentCache =
        toml::from_str(&raw).with_context(|| format!("parsing {}", path.display()))?;
    Ok(cache)
}

/// Persist `cache` back to `path` atomically (write to a sibling temp file,
/// flush/sync, then rename into place), creating the parent dir if missing.
/// Pretty-prints so humans can inspect or hand-edit if needed.
pub fn write_cache(path: &Path, cache: &DeploymentCache) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let body = toml::to_string_pretty(cache).context("serializing deployment cache")?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("deployments.toml");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let write_res = (|| -> Result<()> {
        let mut file = std::fs::File::create(&tmp_path)
            .with_context(|| format!("creating temp cache {}", tmp_path.display()))?;
        file.write_all(body.as_bytes())
            .with_context(|| format!("writing temp cache {}", tmp_path.display()))?;
        file.sync_all()
            .with_context(|| format!("syncing temp cache {}", tmp_path.display()))?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "atomically replacing {} from {}",
                path.display(),
                tmp_path.display()
            )
        });
    }
    Ok(())
}

/// Insert/replace one contract's deployment entry, preserving every
/// other entry + the journal section. Read-modify-write — safe for
/// concurrent contract-name-disjoint deploys (the surrounding
/// runtime serialises submissions per process).
pub fn update_cache(path: &Path, name: &str, entry: DeploymentEntry) -> Result<()> {
    let mut cache = read_cache(path)?;
    cache.contracts.insert(name.to_owned(), entry);
    write_cache(path, &cache)
}

/// Insert/replace one contract's journal entry, preserving the
/// `[contracts.*]` section. Cheap to call — used on every state
/// transition so a `kill -9` mid-deploy still leaves a usable
/// diagnostic trail.
pub fn write_journal(path: &Path, name: &str, entry: JournalEntry) -> Result<()> {
    let mut cache = read_cache(path)?;
    cache.journal.insert(name.to_owned(), entry);
    write_cache(path, &cache)
}

/// One finished deployment, as the cache records it.
#[derive(Debug, Clone, Copy)]
pub struct Deployed<'a> {
    pub network: &'a str,
    pub name: &'a str,
    /// The contract's compiled output; its `keys` are hashed.
    pub contract_dir: &'a Path,
    pub moon_ir: &'a Path,
    pub address: &'a str,
    pub tx_hash: &'a str,
    /// What finished it, as the journal's last step.
    pub step: &'a str,
}

/// Record `deployed` under `project_root`: its cache entry, and a
/// completed journal entry, so `moonproof contract list`, `verify` and
/// `deploy --resume` see it.
///
/// # Errors
///
/// When the IR or the keys do not hash, or the cache does not write.
pub fn record_deployed(project_root: &Path, deployed: Deployed<'_>) -> Result<()> {
    let cache_path = deployment_cache_path(project_root, deployed.network);
    let mpir_hash = moonproof_utils::sha256_file_hex(deployed.moon_ir)
        .with_context(|| format!("hashing {}", deployed.moon_ir.display()))?;
    let manifest_hash = moonproof_utils::sha256_dir(&deployed.contract_dir.join("keys"))
        .with_context(|| format!("hashing {}/keys", deployed.contract_dir.display()))?;
    let plan_hash = compute_plan_hash(
        deployed.network,
        &mpir_hash,
        &manifest_hash,
        &serde_json::Value::Null,
    );
    update_cache(
        &cache_path,
        deployed.name,
        DeploymentEntry {
            address: deployed.address.to_owned(),
            tx_hash: deployed.tx_hash.to_owned(),
            mpir_hash,
            manifest_hash,
        },
    )?;
    let now = chrono::Utc::now().to_rfc3339();
    write_journal(
        &cache_path,
        deployed.name,
        JournalEntry {
            state: JournalState::Completed,
            plan_hash,
            started_at: now.clone(),
            finished_at: Some(now),
            retry_count: 0,
            last_step: Some(deployed.step.to_owned()),
            last_error: None,
        },
    )
}

/// Compute a stable hash of the deploy's typed inputs. Two attempts
/// with the same inputs share the same hash — `--resume` uses this
/// for reconciliation against a recorded journal entry.
#[must_use]
pub fn compute_plan_hash(
    network_name: &str,
    mpir_hash: &str,
    manifest_hash: &str,
    constructor_args: &serde_json::Value,
) -> String {
    let canon = serde_json::to_string(constructor_args).unwrap_or_default();
    moonproof_utils::Sha256Builder::new()
        .add(network_name.as_bytes())
        .add(b"\n")
        .add(mpir_hash.as_bytes())
        .add(b"\n")
        .add(manifest_hash.as_bytes())
        .add(b"\n")
        .add(canon.as_bytes())
        .finalize_hex()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_then_read_round_trips_a_single_contract_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("localdev.toml");
        let entry = DeploymentEntry {
            address: "0xabc".to_owned(),
            tx_hash: "0xdef".to_owned(),
            mpir_hash: "ir".to_owned(),
            manifest_hash: "mf".to_owned(),
        };
        update_cache(&path, "bboard", entry.clone()).unwrap();
        let cache = read_cache(&path).unwrap();
        assert_eq!(cache.contracts.len(), 1);
        let got = cache.contracts.get("bboard").unwrap();
        assert_eq!(got.address, entry.address);
        assert_eq!(got.tx_hash, entry.tx_hash);
    }

    #[test]
    fn a_cache_written_before_the_mpir_rename_still_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("localdev.toml");
        std::fs::write(
            &path,
            "[contracts.bboard]\naddress = \"0xabc\"\ntx_hash = \"0xdef\"\n\
             runtime_ir_hash = \"ir\"\nmanifest_hash = \"mf\"\n",
        )
        .unwrap();
        let cache = read_cache(&path).unwrap();
        assert_eq!(cache.contracts["bboard"].mpir_hash, "ir");
    }

    #[test]
    fn a_recorded_deployment_is_cached_and_journaled_complete() {
        let project = tempfile::tempdir().unwrap();
        let contract = tempfile::tempdir().unwrap();
        std::fs::create_dir(contract.path().join("keys")).unwrap();
        std::fs::write(contract.path().join("keys/increment.verifier"), b"vk").unwrap();
        let ir = contract.path().join("contract.mpir");
        std::fs::write(&ir, b"ir").unwrap();
        record_deployed(
            project.path(),
            Deployed {
                network: "localdev",
                name: "counter",
                contract_dir: contract.path(),
                moon_ir: &ir,
                address: "ab12",
                tx_hash: "cd34",
                step: "submit-deploy",
            },
        )
        .unwrap();
        let cache = read_cache(&deployment_cache_path(project.path(), "localdev")).unwrap();
        let entry = &cache.contracts["counter"];
        assert_eq!(
            (entry.address.as_str(), entry.tx_hash.as_str()),
            ("ab12", "cd34")
        );
        assert_eq!(
            entry.mpir_hash,
            moonproof_utils::sha256_file_hex(&ir).unwrap()
        );
        let journal = &cache.journal["counter"];
        assert_eq!(journal.state, JournalState::Completed);
        assert_eq!(journal.last_step.as_deref(), Some("submit-deploy"));
    }

    #[test]
    fn missing_file_reads_as_empty_cache_not_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nope.toml");
        let cache = read_cache(&path).unwrap();
        assert!(cache.contracts.is_empty());
        assert!(cache.journal.is_empty());
    }

    #[test]
    fn update_preserves_journal_and_journal_preserves_contracts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("localdev.toml");
        update_cache(
            &path,
            "a",
            DeploymentEntry {
                address: "0x1".to_owned(),
                tx_hash: "0x2".to_owned(),
                mpir_hash: "ir".to_owned(),
                manifest_hash: "mf".to_owned(),
            },
        )
        .unwrap();
        write_journal(
            &path,
            "a",
            JournalEntry {
                state: JournalState::Completed,
                plan_hash: "ph".to_owned(),
                started_at: "2026-01-01T00:00:00Z".to_owned(),
                finished_at: Some("2026-01-01T00:00:01Z".to_owned()),
                retry_count: 0,
                last_step: None,
                last_error: None,
            },
        )
        .unwrap();
        let cache = read_cache(&path).unwrap();
        assert_eq!(cache.contracts.len(), 1);
        assert_eq!(cache.journal.len(), 1);
    }

    #[test]
    fn plan_hash_is_stable_across_runs() {
        let h1 = compute_plan_hash("localdev", "ir", "mf", &serde_json::json!({"a": 1}));
        let h2 = compute_plan_hash("localdev", "ir", "mf", &serde_json::json!({"a": 1}));
        assert_eq!(h1, h2);
    }

    #[test]
    fn plan_hash_differs_when_inputs_differ() {
        let h1 = compute_plan_hash("localdev", "ir", "mf", &serde_json::json!({"a": 1}));
        let h2 = compute_plan_hash("localdev", "ir", "mf", &serde_json::json!({"a": 2}));
        assert_ne!(h1, h2);
    }

    #[test]
    fn atomic_write_leaves_no_temp_files_on_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("localdev.toml");
        for i in 0..3 {
            update_cache(
                &path,
                "counter",
                DeploymentEntry {
                    address: format!("0x{i}"),
                    tx_hash: format!("0xtx{i}"),
                    mpir_hash: "ir".into(),
                    manifest_hash: "mf".into(),
                },
            )
            .unwrap();
        }
        let entries: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(std::result::Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["localdev.toml"]);
        let cache = read_cache(&path).unwrap();
        assert_eq!(cache.contracts["counter"].address, "0x2");
    }
}
