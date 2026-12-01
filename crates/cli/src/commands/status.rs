//! `moonproof status` — single-command project, network, wallet, and
//! contract deployment dashboard (human tables + `--json`).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::cli::StatusArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::output;
use crate::wallet::{chain, paths as wallet_paths};

const PROBE_TIMEOUT: Duration = Duration::from_millis(1_500);

#[derive(Debug, Serialize)]
struct StatusReport {
    project: ProjectSummary,
    network: NetworkSummary,
    wallet: WalletSummary,
    contracts: Vec<ContractRow>,
}

#[derive(Debug, Serialize)]
struct ProjectSummary {
    name: Option<String>,
    language: Option<String>,
    root: String,
    codegen_targets: Vec<CodegenTargetSummary>,
}

#[derive(Debug, Serialize)]
struct CodegenTargetSummary {
    lang: String,
    out_dir: String,
}

#[derive(Debug, Serialize)]
struct NetworkSummary {
    name: String,
    network_id: String,
    node_ws: String,
    indexer_http: String,
    proof_server: Option<String>,
    indexer_reachable: Option<bool>,
    proof_server_reachable: Option<bool>,
}

#[derive(Debug, Serialize)]
struct WalletSummary {
    default_wallet: Option<String>,
    keystores: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ContractRow {
    name: String,
    source: String,
    built: bool,
    ir_bytes: Option<u64>,
    deployed_address: Option<String>,
    env_var: Option<String>,
}

pub fn run(args: &StatusArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    let network = chain::resolve_network(args.network.as_deref())?;
    let cache_path = deploy::deployment_cache_path(&project_root, &network.name);
    let cache = deploy::read_cache(&cache_path).unwrap_or_default();

    let (indexer_reachable, proof_server_reachable) = if args.offline {
        (None, None)
    } else {
        probe_endpoints(&network.indexer_http, network.proof_server_url.as_deref())?
    };

    let codegen_targets: Vec<CodegenTargetSummary> =
        cfg.merged.codegen.as_ref().map_or_default(|cg| {
            cg.targets
                .iter()
                .map(|t| CodegenTargetSummary {
                    lang: t.lang.clone(),
                    out_dir: t.out.clone().unwrap_or_else(|| "(default)".to_owned()),
                })
                .collect()
        });

    let project = ProjectSummary {
        name: cfg.merged.project.as_ref().and_then(|p| p.name.clone()),
        language: cfg.merged.project.as_ref().and_then(|p| p.language.clone()),
        root: project_root.display().to_string(),
        codegen_targets,
    };

    let keystores = list_keystore_names();
    let default_wallet = cfg
        .merged
        .wallet
        .as_ref()
        .and_then(|w| w.default_wallet.clone());

    let mut contracts_map: BTreeMap<String, ContractRow> = BTreeMap::new();
    for (name, section) in &cfg.merged.contracts {
        let ir_bytes =
            resolve_contract_ir_bytes(&project_root, name, section.output_dir.as_deref());
        let deployed_address = cache.contracts.get(name).map(|c| c.address.clone());
        contracts_map.insert(
            name.clone(),
            ContractRow {
                name: name.clone(),
                source: section.source.clone().unwrap_or_default(),
                built: ir_bytes.is_some(),
                ir_bytes,
                deployed_address,
                env_var: section.env_var.clone(),
            },
        );
    }

    let report = StatusReport {
        project,
        network: NetworkSummary {
            name: network.name,
            network_id: network.network_id.to_string(),
            node_ws: network.node_ws,
            indexer_http: network.indexer_http,
            proof_server: network.proof_server_url,
            indexer_reachable,
            proof_server_reachable,
        },
        wallet: WalletSummary {
            default_wallet,
            keystores,
        },
        contracts: contracts_map.into_values().collect(),
    };

    if output::is_json(false) {
        output::print_json(&report)?;
        return Ok(());
    }

    render_human(&report);
    Ok(())
}

fn probe_endpoints(
    indexer_http: &str,
    proof_server: Option<&str>,
) -> Result<(Option<bool>, Option<bool>)> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    let client = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .build()
        .context("building HTTP probe client")?;

    let indexer_url = indexer_http.to_owned();
    let prover_url = proof_server.map(str::to_owned);

    Ok(rt.block_on(async move {
        let idx_fut = async {
            let ready = format!("{}/ready", indexer_url.trim_end_matches('/'));
            if let Ok(resp) = client.get(&ready).send().await {
                if resp.status().is_success() {
                    return true;
                }
            }
            // Fallback: POST a minimal GraphQL introspection ping on the configured URI.
            client
                .post(&indexer_url)
                .json(&serde_json::json!({ "query": "{ __typename }" }))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
        };

        let prover_fut = async {
            match prover_url {
                Some(ref url) => {
                    let health = format!("{}/health", url.trim_end_matches('/'));
                    let ok = client
                        .get(&health)
                        .send()
                        .await
                        .is_ok_and(|r| r.status().is_success());
                    Some(ok)
                }
                None => None,
            }
        };

        let (idx_ok, prover_ok) = tokio::join!(idx_fut, prover_fut);
        (Some(idx_ok), prover_ok)
    }))
}

fn resolve_contract_ir_bytes(
    project_root: &Path,
    name: &str,
    configured_out: Option<&str>,
) -> Option<u64> {
    let mut candidates = Vec::new();
    if let Some(out) = configured_out {
        let base = project_root.join(out);
        candidates.push(base.join("runtime-ir.cbor"));
        candidates.push(base.join(name).join("runtime-ir.cbor"));
        candidates.push(base.join("compiler/contract-info.json"));
    }
    candidates.push(
        project_root
            .join("managed")
            .join(name)
            .join("runtime-ir.cbor"),
    );
    candidates.push(
        project_root
            .join("managed")
            .join(name)
            .join("compiler/contract-info.json"),
    );
    candidates.push(
        project_root
            .join(".moonproof/managed")
            .join(name)
            .join("runtime-ir.cbor"),
    );
    candidates
        .into_iter()
        .find_map(|p| std::fs::metadata(p).ok().map(|m| m.len()))
}

fn list_keystore_names() -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(project) = wallet_paths::list_keystore_names(crate::cli::Scope::Project) {
        names.extend(project);
    }
    if let Ok(user) = wallet_paths::list_keystore_names(crate::cli::Scope::User) {
        for n in user {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    names.sort();
    names
}

fn reachability_badge(state: Option<bool>) -> String {
    match state {
        Some(true) => output::style::green("reachable"),
        Some(false) => output::style::red("unreachable"),
        None => output::style::dim("skipped"),
    }
}

fn render_human(report: &StatusReport) {
    output::section("Project");
    let mut kv = output::Kv::new();
    kv.row(
        "name",
        report.project.name.as_deref().unwrap_or("(unnamed)"),
    );
    kv.row(
        "language",
        report.project.language.as_deref().unwrap_or("rust"),
    );
    kv.row("root", &report.project.root);
    if !report.project.codegen_targets.is_empty() {
        let targets: Vec<String> = report
            .project
            .codegen_targets
            .iter()
            .map(|t| format!("{} -> {}", t.lang, t.out_dir))
            .collect();
        kv.row("codegen", targets.join(", "));
    }
    kv.print();

    println!();
    output::section("Network");
    let mut nkv = output::Kv::new();
    nkv.row(
        "active",
        format!("{} ({})", report.network.name, report.network.network_id),
    );
    nkv.row("node_ws", &report.network.node_ws);
    nkv.row(
        "indexer",
        format!(
            "{} [{}]",
            report.network.indexer_http,
            reachability_badge(report.network.indexer_reachable)
        ),
    );
    if let Some(ref ps) = report.network.proof_server {
        nkv.row(
            "proof_server",
            format!(
                "{ps} [{}]",
                reachability_badge(report.network.proof_server_reachable)
            ),
        );
    }
    nkv.print();

    println!();
    output::section("Wallet");
    let mut wkv = output::Kv::new();
    wkv.row(
        "default",
        report.wallet.default_wallet.as_deref().unwrap_or("(none)"),
    );
    wkv.row(
        "keystores",
        if report.wallet.keystores.is_empty() {
            "(none)".to_owned()
        } else {
            report.wallet.keystores.join(", ")
        },
    );
    wkv.print();

    println!();
    output::section(&format!("Contracts ({})", report.contracts.len()));
    if report.contracts.is_empty() {
        output::hint("no [contracts.*] entries declared in moonproof.toml");
        return;
    }
    let mut table = output::Table::new(&["contract", "build", "deployed", "env var"]).with_rule();
    for c in &report.contracts {
        let build_cell = match c.ir_bytes {
            Some(bytes) => output::style::green(&format!("built ({} KB)", bytes / 1024)),
            None => output::style::yellow("missing"),
        };
        let deployed_cell = c.deployed_address.as_deref().map_or_else(
            || output::style::dim("-"),
            |addr| {
                if addr.len() > 16 {
                    output::style::hash(&format!("{}…{}", &addr[..10], &addr[addr.len() - 6..]))
                } else {
                    output::style::hash(addr)
                }
            },
        );
        let env_cell = c
            .env_var
            .as_deref()
            .map_or_else(|| output::style::dim("-"), output::style::cyan);
        table.row([
            output::style::bold(&c.name),
            build_cell,
            deployed_cell,
            env_cell,
        ]);
    }
    table.print();
}
