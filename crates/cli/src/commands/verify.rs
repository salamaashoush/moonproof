//! `moonproof verify` — reconcile deployed contracts' on-chain
//! verifier keys against the local build's `keys/<circuit>.verifier`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use hex::FromHex;
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_contracts::verify_contract_state;
use moonproof_contracts::providers::{FileSystemZkConfigProvider, IndexerPublicDataProvider, ZkConfigProvider};
use moonproof_contracts::types::{CircuitId, VerifierKey};

use crate::cli::VerifyArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::config::schema::ContractSection;
use crate::wallet::chain;

pub fn run(args: VerifyArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args))
}

async fn run_async(args: VerifyArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));

    let network = chain::resolve_network(args.network.as_deref())?;
    let cache_path = deploy::deployment_cache_path(&project_root, &network.name);
    let cache = deploy::read_cache(&cache_path)?;

    // Pick targets: requested names → those names; empty → every
    // contract that has a cache entry. Honest about which contracts
    // we actually have an address for.
    let names: Vec<String> = if args.contracts.is_empty() {
        cache.contracts.keys().cloned().collect()
    } else {
        args.contracts.clone()
    };
    if names.is_empty() {
        println!("no contracts to verify (cache empty for network `{}`)", network.name);
        return Ok(());
    }

    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&network.indexer_http)
            .map_err(|e| anyhow!("build IndexerPublicDataProvider: {e}"))?,
    );

    let mut any_mismatch = false;
    for name in &names {
        let outcome = verify_one(
            &cfg.merged.contracts,
            name,
            &project_root,
            &cache,
            args.address.as_deref(),
            &public_data,
        )
        .await;
        match outcome {
            Ok(report) => {
                if !report.fully_matches() {
                    any_mismatch = true;
                }
                emit_line(name, &report, args.json);
            }
            Err(e) => {
                any_mismatch = true;
                emit_error(name, &e, args.json);
            }
        }
    }

    if any_mismatch {
        bail!("one or more contracts failed verification");
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct VerifyReport {
    pub address: String,
    pub matched: Vec<String>,
    pub mismatched: Vec<String>,
}

impl VerifyReport {
    fn fully_matches(&self) -> bool {
        self.mismatched.is_empty()
    }
}

async fn verify_one(
    contracts: &std::collections::BTreeMap<String, ContractSection>,
    name: &str,
    project_root: &Path,
    cache: &deploy::DeploymentCache,
    address_override: Option<&str>,
    public_data: &Arc<IndexerPublicDataProvider>,
) -> Result<VerifyReport> {
    let section = contracts
        .get(name)
        .ok_or_else(|| anyhow!("no [contracts.{name}] in moonproof.toml"))?;
    let address_hex = match address_override {
        Some(s) => s.to_owned(),
        None => cache
            .contracts
            .get(name)
            .map(|e| e.address.clone())
            .ok_or_else(|| {
                anyhow!(
                    "no deployment cache entry for `{name}`; deploy first or pass --address"
                )
            })?,
    };
    let address = parse_contract_address(&address_hex)?;
    let contract_dir = contract_output_dir(project_root, name, section);

    // Load every provable circuit's local verifier key from the
    // contract's `keys/<circuit>.verifier` via the same provider
    // deploy uses. Match by circuit name from the local IR.
    let zk_config = FileSystemZkConfigProvider::new(contract_dir.clone());
    let typed = moonproof_codegen_core::load_typed_contract_ir(name, &contract_dir)
        .with_context(|| format!("loading typed IR for `{name}`"))?;

    let mut local_keys: Vec<(CircuitId, VerifierKey)> = Vec::new();
    for circuit in &typed.runtime_ir.constructor.register_operations {
        let id = CircuitId::new(circuit.clone());
        let vk = zk_config
            .get_verifier_key(&id)
            .await
            .with_context(|| format!("loading local verifier key for `{circuit}`"))?;
        local_keys.push((id, vk));
    }

    use moonproof_contracts::providers::PublicDataProvider;
    let on_chain = public_data
        .query_contract_state(&address, None)
        .await
        .with_context(|| format!("query_contract_state({address_hex})"))?
        .ok_or_else(|| anyhow!("no contract deployed at {address_hex}"))?;

    let mut matched = Vec::new();
    let mut mismatched = Vec::new();
    for (id, vk) in &local_keys {
        match verify_contract_state(std::slice::from_ref(&(id.clone(), vk.clone())), &on_chain) {
            Ok(()) => matched.push(id.as_str().to_owned()),
            Err(_) => mismatched.push(id.as_str().to_owned()),
        }
    }

    Ok(VerifyReport {
        address: address_hex,
        matched,
        mismatched,
    })
}

fn emit_line(name: &str, report: &VerifyReport, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "name": name,
                "address": report.address,
                "matched": report.matched,
                "mismatched": report.mismatched,
                "status": if report.fully_matches() { "ok" } else { "mismatch" },
            })
        );
        return;
    }
    if report.fully_matches() {
        println!(
            "{name}: ok ({} circuit(s) match at {})",
            report.matched.len(),
            report.address
        );
    } else {
        println!(
            "{name}: MISMATCH at {} — {} circuit(s) diverged: {}",
            report.address,
            report.mismatched.len(),
            report.mismatched.join(", ")
        );
    }
}

fn emit_error(name: &str, err: &anyhow::Error, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "name": name,
                "status": "error",
                "error": format!("{err:#}"),
            })
        );
    } else {
        eprintln!("{name}: {err:#}");
    }
}

fn parse_contract_address(s: &str) -> Result<ContractAddress> {
    let trimmed = s.trim_start_matches("0x");
    let bytes = <[u8; 32]>::from_hex(trimmed)
        .map_err(|e| anyhow!("contract address is not 32-byte hex: {e}"))?;
    Ok(ContractAddress(HashOutput(bytes)))
}

fn contract_output_dir(project_root: &Path, name: &str, section: &ContractSection) -> PathBuf {
    if let Some(d) = &section.output_dir {
        return project_root.join(d);
    }
    moonproof_config::paths::managed_dir(project_root, name)
}
