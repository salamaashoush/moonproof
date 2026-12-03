//! `moonproof deploy` — thin CLI I/O shell over the sans-I/O
//! [`moonproof_session::deploy::DeployMachine`].

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_codegen_core::{load_typed_contract_ir, TypedContractIR};
pub(crate) use moonproof_config::paths::{contract_output_dir, locate_runtime_ir};
use moonproof_contracts::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider, InProcessProofProvider,
    IndexerPublicDataProvider, NodeClientMidnightProvider,
};
use moonproof_contracts::types::{CircuitId, CoinPublicKey, EncPublicKey, VerifierKey};
use moonproof_contracts::{
    deploy_contract, deploy_contract_incremental, measure_deploy_tx, plan_deploy, DeployOptions,
    FeeBalancingConfig, IncrementalDeployOptions, PassFee, PassFees, PlannedCircuit,
    TransactionBudget, DEFAULT_MAX_TX_BYTES,
};
use moonproof_node_client::SubmissionStage;
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::IrExecutable;
use moonproof_session::deploy::{
    build_deploy_plan, resolve_targets, toml_to_runtime, DeployAction, DeployMachine,
    DeployMachineConfig, DeployPlan, DeployTargetPlan, SkipReason, DEFAULT_MAX_DUST_RETRIES,
};
pub(crate) use moonproof_session::deployments::{
    deployment_cache_path, read_cache, update_cache, write_journal, DeploymentCache,
};
use moonproof_wallet::TokenType;
use url::Url;

use crate::cli::{DeployArgs, WaitMode};
use crate::config::resolver::resolve;
use crate::config::schema::{ContractSection, PrivateStateSection};
use crate::wallet::{chain, private_state as wallet_private_state, unlock as ks_unlock};

const REGISTER_DUST_BACKOFF: Duration = Duration::from_secs(6);

pub fn run(args: DeployArgs, no_keychain: bool) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args, no_keychain))
}

async fn run_async(args: DeployArgs, no_keychain: bool) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg.project_root()?;

    let network = chain::resolve_network(args.network.as_deref())?;
    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        "deploy contract(s) on mainnet",
    )?;

    let json = crate::output::is_json(false);
    let target_sections = resolve_targets(&cfg.merged.contracts, &args.contracts)?;
    if target_sections.is_empty() {
        if json {
            crate::output::print_json(
                &serde_json::json!({ "deployed": [], "message": "no contracts matched" }),
            )?;
        } else {
            crate::output::hint("no contracts matched — nothing to deploy");
        }
        return Ok(());
    }

    if args.build {
        compile_targets(&args, &cfg, &project_root, &target_sections)?;
    }

    let cache_path = deployment_cache_path(&project_root, &network.name);
    let cache = read_cache(&cache_path)?;

    if args.dry_run {
        return emit_dry_run(&project_root, &network.name, &target_sections, json);
    }

    let mut planned_targets = Vec::with_capacity(target_sections.len());
    let mut section_map: BTreeMap<String, ContractSection> = BTreeMap::new();
    let mut plans_for_output = Vec::new();
    for (name, section) in &target_sections {
        let plan = build_deploy_plan(&project_root, &network.name, name, section, &cache)
            .with_context(|| format!("planning {name}"))?;
        if args.plan {
            plans_for_output.push(plan);
        } else {
            planned_targets.push(DeployTargetPlan {
                plan,
                depends_on: section.depends_on.clone(),
            });
            section_map.insert(name.clone(), section.clone());
        }
    }
    if args.plan {
        if plans_for_output.len() == 1 {
            crate::output::print_json(&plans_for_output[0])?;
        } else {
            crate::output::print_json(&plans_for_output)?;
        }
        return Ok(());
    }

    let machine = DeployMachine::new(
        planned_targets,
        cache,
        DeployMachineConfig {
            force: args.force,
            resume: args.resume,
            max_dust_retries: DEFAULT_MAX_DUST_RETRIES,
        },
    );

    if machine.all_completed_for_resume() {
        if json {
            crate::output::print_json(
                &serde_json::json!({ "resumed": 0, "message": "every requested contract is already completed" }),
            )?;
        } else {
            crate::output::success(
                "nothing to resume — every requested contract is already completed",
            );
        }
        return Ok(());
    }

    // Fail fast on hash/journal divergence before unlocking keystore or hitting network.
    machine.preflight()?;

    let ks_name = resolve_keystore_name(&cfg, args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&ks_name, no_keychain)?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network: network.clone(),
        wallet,
        node: node.clone(),
    };
    let synced = chain::sync_wallet(&session).await?;
    check_wallet_funded(&synced, &session)?;

    let private_state_cfg = cfg.merged.private_state.clone();
    Box::pin(drive_machine(
        machine,
        &section_map,
        &project_root,
        &session,
        synced,
        &cache_path,
        &args,
        private_state_cfg.as_ref(),
    ))
    .await
}

#[allow(clippy::too_many_arguments)]
async fn drive_machine(
    mut machine: DeployMachine,
    sections: &BTreeMap<String, ContractSection>,
    project_root: &Path,
    session: &chain::WalletSession,
    mut synced: chain::FacadeState,
    cache_path: &Path,
    args: &DeployArgs,
    private_state_cfg: Option<&PrivateStateSection>,
) -> Result<()> {
    let json = crate::output::is_json(false);

    loop {
        match machine.next_action() {
            DeployAction::Skip {
                name,
                address,
                reason,
            } => {
                let outcome = ContractOutcome::AlreadyDeployed {
                    address: address.unwrap_or_default(),
                    cached: matches!(
                        reason,
                        SkipReason::CacheHit | SkipReason::ResumeAlreadyCompleted
                    ),
                };
                emit_line(&name, &outcome, json);
            }
            DeployAction::SkipBlockedByDependency {
                name,
                failed_dependency,
            } => {
                emit_blocked_line(&name, &failed_dependency, json);
            }
            DeployAction::RetryAfterDustBackoff {
                name,
                attempt,
                max_retries,
            } => {
                eprintln!(
                    "  dust-accrual race on attempt {attempt}/{max_retries} for `{name}`; retrying in {}s",
                    REGISTER_DUST_BACKOFF.as_secs(),
                );
                tokio::time::sleep(REGISTER_DUST_BACKOFF).await;
                synced = chain::sync_wallet(session).await?;
            }
            DeployAction::Deploy {
                name,
                plan,
                attempt,
                needs_wallet_resync,
            } => {
                if needs_wallet_resync {
                    synced = chain::sync_wallet(session).await?;
                }
                let section = &sections[&name];
                let started_at = chrono::Utc::now().to_rfc3339();
                write_journal(
                    cache_path,
                    &name,
                    machine.make_step_journal(&name, "build-providers", &started_at, attempt, None),
                )?;
                let outcome = Box::pin(execute_deploy_attempt(
                    project_root,
                    &plan,
                    section,
                    session,
                    &synced,
                    args,
                    private_state_cfg,
                ))
                .await;
                record_attempt_outcome(
                    &mut machine,
                    cache_path,
                    &name,
                    &started_at,
                    attempt,
                    outcome,
                    json,
                )?;
            }
            DeployAction::Done(summary) => return summary.into_result(),
        }
    }
}

fn record_attempt_outcome(
    machine: &mut DeployMachine,
    cache_path: &Path,
    name: &str,
    started_at: &str,
    attempt: u32,
    outcome: std::result::Result<ContractOutcome, AttemptError>,
    json: bool,
) -> Result<()> {
    let finished_at = chrono::Utc::now().to_rfc3339();
    match outcome {
        Ok(ok) => {
            let (entry, journal) = machine.record_deployed(
                name,
                ok.address(),
                ok.tx_hash(),
                ok.step_label(),
                started_at,
                &finished_at,
                attempt,
            );
            update_cache(cache_path, name, entry)?;
            write_journal(cache_path, name, journal)?;
            emit_line(name, &ok, json);
        }
        Err(err) => {
            let msg = format!("{:#}", err.err);
            let (will_retry, journal) = machine.record_failed(
                name,
                err.step,
                &msg,
                started_at,
                &finished_at,
                err.retryable_dust,
            );
            write_journal(cache_path, name, journal)?;
            if !will_retry {
                emit_failure_line(name, &err.err, json);
            }
        }
    }
    Ok(())
}

struct AttemptError {
    step: &'static str,
    err: anyhow::Error,
    retryable_dust: bool,
}

impl AttemptError {
    fn fatal(step: &'static str, err: anyhow::Error) -> Self {
        Self {
            step,
            err,
            retryable_dust: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_deploy_attempt(
    project_root: &Path,
    plan: &DeployPlan,
    section: &ContractSection,
    session: &chain::WalletSession,
    synced: &chain::FacadeState,
    args: &DeployArgs,
    private_state_cfg: Option<&PrivateStateSection>,
) -> std::result::Result<ContractOutcome, AttemptError> {
    let name = &plan.name;
    let contract_dir = &plan.contract_dir;
    let typed = load_typed_contract_ir(name, contract_dir)
        .with_context(|| format!("loading typed IR for `{name}`"))
        .map_err(|e| AttemptError::fatal("load-ir", e))?;
    let providers = build_providers_with_callees(
        session,
        contract_dir,
        project_root,
        private_state_cfg,
        &[],
        None,
        args.wait,
    )
    .map_err(|e| AttemptError::fatal("build-providers", e))?;
    let sentinels = build_deploy_sentinels(project_root, &session.network.name, session, synced)
        .map_err(|e| AttemptError::fatal("build-sentinels", e))?;
    let constructor_args = build_constructor_args(section, &typed, &sentinels)
        .map_err(|e| AttemptError::fatal("encode-constructor-args", e))?;
    let executable = IrExecutable::from_path(
        &plan.runtime_ir_path,
        Arc::new(moonproof_runtime::NoWitnesses),
    )
    .with_context(|| format!("loading IrExecutable for `{name}`"))
    .map_err(|e| AttemptError::fatal("load-executable", e))?;
    let planned = load_planned_circuits(&typed, &providers)
        .await
        .map_err(|e| AttemptError::fatal("load-verifier-keys", e))?;
    let executable = Arc::new(attach_verifier_keys(executable, &planned));

    let dust_sk = session.wallet.dust_secret_key();
    let block_ts = synced.chain_tip_ts();
    let ttl = chain::ttl_from(block_ts);
    let fee_balancing = FeeBalancingConfig::from_synced(synced, dust_sk, ttl);

    let deploy_opts = DeployOptions {
        constructor_args,
        initial_private_state: moonproof_runtime_ir::RuntimeValue::Null,
        signing_key: None,
        additional_coin_enc_public_key_mappings: None,
        current_time: block_ts,
        network_id: session.network.network_id.to_string(),
        persistent_state: None,
        fee_balancing: Some(fee_balancing),
        register_circuits: None,
    };

    let max_tx_bytes = args.max_tx_bytes.unwrap_or(DEFAULT_MAX_TX_BYTES);
    let ledger_parameters = synced.ledger_parameters().clone();
    if args.incremental || section.incremental.unwrap_or(false) {
        return submit_incremental(
            name,
            session,
            executable,
            providers,
            deploy_opts,
            planned,
            max_tx_bytes,
            ledger_parameters,
        )
        .await;
    }

    let budget = TransactionBudget::new(&ledger_parameters, max_tx_bytes);
    ensure_single_shot_fits(
        name,
        &executable,
        &providers,
        &deploy_opts,
        &planned,
        &budget,
        &ledger_parameters,
    )
    .await
    .map_err(|e| AttemptError::fatal("oversize-precheck", e))?;

    let mut rng = new_entropy_rng();
    match Box::pin(deploy_contract(
        &mut rng,
        executable,
        providers,
        deploy_opts,
    ))
    .await
    {
        Ok(deployed) => Ok(ContractOutcome::Deployed {
            address: moonproof_runtime::state::contract_address_to_hex(deployed.contract_address()),
            tx_hash: deployed.finalized_deploy_tx().tx_hash.0.clone(),
        }),
        Err(e) => {
            let retryable_dust = format!("{e}").to_lowercase().contains("dust");
            Err(AttemptError {
                step: "submit-deploy",
                err: anyhow!(e),
                retryable_dust,
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn submit_incremental(
    name: &str,
    session: &chain::WalletSession,
    executable: Arc<IrExecutable<moonproof_runtime::NoWitnesses>>,
    providers: Arc<ErasedProviders>,
    deploy: DeployOptions,
    circuits: Vec<PlannedCircuit>,
    max_tx_bytes: usize,
    ledger_parameters: moonproof_ledger::ledger::structure::LedgerParameters,
) -> std::result::Result<ContractOutcome, AttemptError> {
    let pass_fees = CliPassFees { session };
    let opts = IncrementalDeployOptions {
        deploy,
        circuits,
        max_tx_bytes,
        ledger_parameters,
        network_id: session.network.network_id.to_string(),
        pass_fees: &pass_fees,
        sync_timeout: Duration::from_secs(180),
    };
    let mut rng = new_entropy_rng();
    match Box::pin(deploy_contract_incremental(
        &mut rng, executable, providers, opts,
    ))
    .await
    {
        Ok(outcome) => Ok(ContractOutcome::DeployedIncremental {
            address: moonproof_runtime::state::contract_address_to_hex(
                outcome.contract.contract_address(),
            ),
            tx_hash: outcome.contract.finalized_deploy_tx().tx_hash.0.clone(),
            maintenance_passes: outcome.maintenance_passes.len(),
            circuits: outcome.plan.total_circuits(),
        }),
        Err(e) => Err(AttemptError {
            step: "incremental-deploy",
            err: anyhow!(e).context(format!(
                "incremental deploy of `{name}` failed (re-run with --incremental to resume; already-installed circuits are skipped)"
            )),
            retryable_dust: false,
        }),
    }
}

fn compile_targets(
    args: &DeployArgs,
    cfg: &crate::config::resolver::ResolvedConfig,
    project_root: &Path,
    target_sections: &[(String, ContractSection)],
) -> Result<()> {
    let ir_source = crate::commands::compactc::resolve_ir_source(
        args.ir_source,
        cfg.merged.toolchain.as_ref(),
    )?;
    for (name, _) in target_sections {
        let (compiled, up_to_date) = crate::commands::compactc::ensure_outputs(
            project_root,
            &cfg.merged.contracts,
            Some(name),
            ir_source,
        )
        .with_context(|| format!("compiling `{name}` before deploy (set `--ir-source fork|lift|auto` to choose how runtime-ir.cbor is produced)"))?;
        if !crate::output::is_json(false) {
            if compiled > 0 {
                crate::output::success(&format!(
                    "built {} {}",
                    crate::output::style::bold(name),
                    crate::output::style::dim("(compactc)")
                ));
            } else if up_to_date > 0 {
                println!(
                    "{} {} {}",
                    crate::output::badge::skip(),
                    crate::output::style::bold(name),
                    crate::output::style::dim("already up-to-date")
                );
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
enum ContractOutcome {
    AlreadyDeployed {
        address: String,
        cached: bool,
    },
    Deployed {
        address: String,
        tx_hash: String,
    },
    DeployedIncremental {
        address: String,
        tx_hash: String,
        maintenance_passes: usize,
        circuits: usize,
    },
}

impl ContractOutcome {
    fn address(&self) -> &str {
        match self {
            Self::AlreadyDeployed { address, .. }
            | Self::Deployed { address, .. }
            | Self::DeployedIncremental { address, .. } => address,
        }
    }

    fn tx_hash(&self) -> &str {
        match self {
            Self::AlreadyDeployed { .. } => "",
            Self::Deployed { tx_hash, .. } | Self::DeployedIncremental { tx_hash, .. } => tx_hash,
        }
    }

    fn step_label(&self) -> &'static str {
        match self {
            Self::AlreadyDeployed { .. } => "cache-hit",
            Self::Deployed { .. } => "submit-deploy",
            Self::DeployedIncremental { .. } => "incremental-deploy",
        }
    }
}

fn emit_dry_run(
    project_root: &Path,
    network_name: &str,
    target_sections: &[(String, ContractSection)],
    json: bool,
) -> Result<()> {
    if json {
        let items: Vec<serde_json::Value> = target_sections
            .iter()
            .map(|(name, section)| {
                serde_json::json!({
                    "dry_run": true,
                    "name": name,
                    "contract_dir": contract_output_dir(project_root, name, section),
                    "network": network_name,
                })
            })
            .collect();
        return crate::output::print_json(&items);
    }
    crate::output::banner("Deploy Dry Run", Some(network_name));
    let mut table = crate::output::Table::new(&["contract", "mode", "source dir", "network"])
        .indent(2)
        .with_rule();
    for (name, section) in target_sections {
        let contract_dir = contract_output_dir(project_root, name, section);
        table.row([
            crate::output::style::bold(name),
            crate::output::style::tag_info("DRY-RUN"),
            crate::output::style::path(&contract_dir.display().to_string()),
            crate::output::style::cyan(network_name),
        ]);
    }
    table.print();
    Ok(())
}

fn emit_line(name: &str, outcome: &ContractOutcome, json: bool) {
    if json {
        match outcome {
            ContractOutcome::AlreadyDeployed { address, cached } => {
                println!(
                    "{}",
                    serde_json::json!({
                        "name": name,
                        "status": "already-deployed",
                        "address": address,
                        "cached": cached,
                    })
                );
            }
            ContractOutcome::Deployed { address, tx_hash } => {
                println!(
                    "{}",
                    serde_json::json!({
                        "name": name,
                        "status": "deployed",
                        "address": address,
                        "tx_hash": tx_hash,
                    })
                );
            }
            ContractOutcome::DeployedIncremental {
                address,
                tx_hash,
                maintenance_passes,
                circuits,
            } => {
                println!(
                    "{}",
                    serde_json::json!({
                        "name": name,
                        "status": "deployed-incremental",
                        "address": address,
                        "tx_hash": tx_hash,
                        "transactions": maintenance_passes + 1,
                        "maintenance_passes": maintenance_passes,
                        "circuits": circuits,
                    })
                );
            }
        }
    } else {
        match outcome {
            ContractOutcome::AlreadyDeployed { address, cached } => {
                let src = if *cached {
                    "cache hit"
                } else {
                    "found on-chain"
                };
                crate::output::info(&format!(
                    "{} already deployed at {} {}",
                    crate::output::style::bold(name),
                    crate::output::style::hash(address),
                    crate::output::style::dim(&format!("({src})"))
                ));
            }
            ContractOutcome::Deployed { address, tx_hash } => {
                crate::output::success(&format!(
                    "{} deployed at {} {}",
                    crate::output::style::bold(name),
                    crate::output::style::hash(address),
                    crate::output::style::dim(&format!(
                        "(tx 0x{})",
                        tx_hash.trim_start_matches("0x")
                    ))
                ));
            }
            ContractOutcome::DeployedIncremental {
                address,
                tx_hash,
                maintenance_passes,
                circuits,
            } => {
                crate::output::success(&format!(
                    "{} deployed at {} {}",
                    crate::output::style::bold(name),
                    crate::output::style::hash(address),
                    crate::output::style::dim(&format!(
                        "({} tx(s): {circuits} circuit(s), tx 0x{} + {maintenance_passes} maintenance pass(es))",
                        maintenance_passes + 1,
                        tx_hash.trim_start_matches("0x"),
                    ))
                ));
            }
        }
    }
}

fn emit_blocked_line(name: &str, failed_dependency: &str, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "name": name,
                "status": "blocked",
                "blocked_by": failed_dependency,
            })
        );
    } else {
        crate::output::warn(&format!(
            "{} skipped {}",
            crate::output::err_style::bold(name),
            crate::output::err_style::dim(&format!("(dependency `{failed_dependency}` failed)"))
        ));
    }
}

fn emit_failure_line(name: &str, err: &anyhow::Error, json: bool) {
    if json {
        println!(
            "{}",
            serde_json::json!({
                "name": name,
                "status": "failed",
                "error": format!("{err:#}"),
            })
        );
    } else {
        crate::output::fail(&format!(
            "{}: {err:#}",
            crate::output::err_style::bold(name)
        ));
    }
}

async fn ensure_single_shot_fits(
    name: &str,
    executable: &Arc<IrExecutable<moonproof_runtime::NoWitnesses>>,
    providers: &Arc<ErasedProviders>,
    deploy_opts: &DeployOptions,
    planned: &[PlannedCircuit],
    budget: &TransactionBudget,
    ledger_parameters: &moonproof_ledger::ledger::structure::LedgerParameters,
) -> Result<()> {
    let mut rng = new_entropy_rng();
    let single_shot = measure_deploy_tx(
        &mut rng,
        executable.as_ref(),
        providers,
        deploy_opts,
        None,
        ledger_parameters,
    )
    .await
    .with_context(|| format!("measuring single-shot deploy for `{name}`"))?;
    if let Some(excess) = budget.excess(&single_shot) {
        let mut rng = new_entropy_rng();
        let plan = plan_deploy(
            &mut rng,
            executable.as_ref(),
            providers,
            deploy_opts,
            planned,
            budget,
            ledger_parameters,
        )
        .await
        .with_context(|| format!("planning incremental deploy for `{name}`"))?;
        bail!(
            "contract `{name}`: a single-shot deploy needs {excess} ({} circuit(s)), so the \
             node would refuse it. Re-run with `--incremental` to deploy across {} \
             transaction(s) (1 deploy + {} maintenance pass(es)); cap transaction size \
             further with `--max-tx-bytes`.",
            planned.len(),
            plan.total_transactions(),
            plan.maintenance_batches.len(),
        );
    }
    Ok(())
}

/// Map the CLI `--wait` flag to a node-client [`SubmissionStage`], defaulting
/// to the network-appropriate stage when omitted.
pub(crate) fn resolve_wait_stage(
    wait: Option<WaitMode>,
    network: &chain::NetworkConfig,
) -> SubmissionStage {
    match wait {
        Some(WaitMode::Submitted) => SubmissionStage::Submitted,
        Some(WaitMode::InBlock) => SubmissionStage::InBlock,
        Some(WaitMode::Finalized) => SubmissionStage::Finalized,
        None => moonproof_wallet::session::default_submission_stage(network),
    }
}

/// Compose a `ContractProviders` bundle from the synced wallet session.
pub(crate) fn build_providers(
    session: &chain::WalletSession,
    contract_dir: &Path,
    project_root: &Path,
    private_state_cfg: Option<&PrivateStateSection>,
) -> Result<Arc<ErasedProviders>> {
    build_providers_with_callees(
        session,
        contract_dir,
        project_root,
        private_state_cfg,
        &[],
        None,
        None,
    )
}

/// Like [`build_providers`], additionally attaching sibling contract ZK configs,
/// a `ContractModuleProvider` for cross-contract calls, and the requested
/// `--wait` submission stage.
pub(crate) fn build_providers_with_callees(
    session: &chain::WalletSession,
    contract_dir: &Path,
    project_root: &Path,
    private_state_cfg: Option<&PrivateStateSection>,
    extra_zk_configs: &[Arc<dyn moonproof_contracts::providers::ZkConfigProvider>],
    contract_modules: Option<Arc<dyn moonproof_contracts::providers::ContractModuleProvider>>,
    wait: Option<WaitMode>,
) -> Result<Arc<ErasedProviders>> {
    let private_state = wallet_private_state::build(project_root, private_state_cfg, session)?;
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&session.network.indexer_http)
            .map_err(|e| anyhow!("build IndexerPublicDataProvider: {e}"))?,
    );
    let zk_config: Arc<dyn moonproof_contracts::providers::ZkConfigProvider> =
        Arc::new(FileSystemZkConfigProvider::new(contract_dir.to_path_buf()));
    let prover_engine =
        Arc::new(ProverEngine::from_env().context("init ProverEngine (MIDNIGHT_PP)")?);
    let mut proof_builder = InProcessProofProvider::new(EngineProvingProvider::new(prover_engine))
        .with_zk_config(zk_config.clone());
    for extra in extra_zk_configs {
        proof_builder = proof_builder.with_zk_config(Arc::clone(extra));
    }
    let proof = Arc::new(proof_builder);

    let zswap = session.wallet.zswap_secret_keys();
    let coin_pk = CoinPublicKey(zswap.coin_public_key().0 .0);
    let enc_pk = encode_enc_pk(&zswap)?;
    let wallet_provider = Arc::new(FacadeWalletProvider::new(coin_pk, enc_pk));

    let _node_url = Url::parse(&session.network.node_ws).context("parsing node WebSocket URL")?;
    let wait_stage = resolve_wait_stage(wait, &session.network);
    let midnight =
        Arc::new(NodeClientMidnightProvider::new(session.node.clone()).with_wait_stage(wait_stage));

    let mut providers = ErasedProviders::builder()
        .private_state(private_state)
        .public_data(public_data)
        .zk_config(zk_config)
        .proof(proof)
        .wallet(wallet_provider)
        .midnight(midnight)
        .build();
    if let Some(modules) = contract_modules {
        providers = providers.with_contract_modules(modules);
    }
    Ok(Arc::new(providers))
}

async fn load_planned_circuits(
    typed: &TypedContractIR,
    providers: &ErasedProviders,
) -> Result<Vec<PlannedCircuit>> {
    use moonproof_contracts::providers::ZkConfigProvider;
    let ops = &typed.runtime_ir.constructor.register_operations;
    let mut out = Vec::with_capacity(ops.len());
    for circuit in ops {
        let id = CircuitId::new(circuit.clone());
        let vk = providers
            .zk_config
            .get_verifier_key(&id)
            .await
            .with_context(|| format!("loading verifier key for `{circuit}`"))?;
        out.push(PlannedCircuit { id, vk });
    }
    Ok(out)
}

fn attach_verifier_keys(
    exec: IrExecutable<moonproof_runtime::NoWitnesses>,
    planned: &[PlannedCircuit],
) -> IrExecutable<moonproof_runtime::NoWitnesses> {
    let keys: std::collections::HashMap<String, VerifierKey> = planned
        .iter()
        .map(|c| (c.id.as_str().to_owned(), c.vk.clone()))
        .collect();
    exec.with_verifier_keys(keys)
}

struct CliPassFees<'a> {
    session: &'a chain::WalletSession,
}

#[async_trait::async_trait]
impl PassFees for CliPassFees<'_> {
    async fn next_pass(&self) -> moonproof_contracts::error::Result<PassFee> {
        let synced = chain::sync_wallet(self.session).await.map_err(|e| {
            moonproof_contracts::error::ContractRuntimeError::Provider {
                provider: "moonproof-deploy-incremental",
                message: format!("re-syncing wallet for maintenance pass: {e:#}"),
            }
        })?;
        let dust_sk = self.session.wallet.dust_secret_key();
        let block_ts = synced.chain_tip_ts();
        let ttl = chain::ttl_from(block_ts);
        Ok(PassFee {
            fee_balancing: FeeBalancingConfig::from_synced(&synced, dust_sk, ttl),
            current_time: block_ts,
        })
    }
}

fn encode_enc_pk(keys: &moonproof_ledger::zswap::keys::SecretKeys) -> Result<EncPublicKey> {
    use moonproof_ledger::serialize::Serializable;
    let mut buf = Vec::new();
    keys.enc_public_key()
        .serialize(&mut buf)
        .map_err(|e| anyhow!("serializing enc public key: {e}"))?;
    let arr: [u8; 32] = buf
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("encryption public key is {} bytes, expected 32", buf.len()))?;
    Ok(EncPublicKey(arr))
}

pub(crate) fn resolve_keystore_name(
    cfg: &crate::config::resolver::ResolvedConfig,
    explicit: Option<&str>,
) -> Result<String> {
    if let Some(n) = explicit {
        return Ok(n.to_owned());
    }
    cfg.merged
        .wallet
        .as_ref()
        .and_then(|w| w.default_wallet.clone())
        .ok_or_else(|| {
            anyhow!(
                "no --wallet given and `[wallet] default_wallet` is not set in \
                 moonproof.toml"
            )
        })
}

pub(crate) fn check_wallet_funded(
    synced: &chain::FacadeState,
    session: &chain::WalletSession,
) -> Result<()> {
    let dust_avail = moonproof_wallet::dust_wallet_balance(&synced.dust, synced.chain_tip_ts());
    if dust_avail > 0 {
        return Ok(());
    }
    let native = TokenType::new("native");
    let night_avail = synced.unshielded.available_balance(&native);
    if night_avail == 0 {
        bail!(
            "deployer wallet has 0 DUST and 0 NIGHT at {} — fund via `moonproof faucet --wallet <name>` \
             (localdev) or the testnet faucet and register for DUST first",
            session.wallet.bech32_address
        );
    }
    bail!(
        "deployer wallet has 0 DUST (NIGHT balance: {night_avail}) — run \
         `moonproof wallet register-dust --wallet <name>` and re-try once DUST accrues",
    );
}

pub(crate) fn build_constructor_args(
    section: &ContractSection,
    typed: &TypedContractIR,
    sentinels: &dyn crate::contract_args::SentinelContext,
) -> Result<moonproof_runtime_ir::RuntimeValue> {
    use moonproof_runtime_ir::RuntimeValue;
    let descriptors = &typed.runtime_ir.constructor.arguments;
    if descriptors.is_empty() {
        if !section.constructor_args.is_empty() {
            bail!(
                "contract `{}` declares no constructor arguments but moonproof.toml provides {} entries",
                typed.contract_name,
                section.constructor_args.len(),
            );
        }
        return Ok(RuntimeValue::Null);
    }
    let mut values = Vec::with_capacity(descriptors.len());
    for arg in descriptors {
        let raw = section.constructor_args.get(&arg.name).ok_or_else(|| {
            anyhow!(
                "constructor argument `{}` (descriptor {}) not found in [contracts.{}.constructor_args]",
                arg.name,
                crate::contract_args::render_type(&arg.arg_type),
                typed.contract_name,
            )
        })?;
        let rv = toml_to_runtime(raw)?;
        let encoded = crate::contract_args::encode_json_argument(&arg.arg_type, rv, sentinels)
            .with_context(|| {
                format!(
                    "encoding constructor argument `{}` for contract `{}`",
                    arg.name, typed.contract_name,
                )
            })?;
        values.push(encoded);
    }
    if values.len() == 1 {
        return Ok(values.into_iter().next().unwrap());
    }
    Ok(RuntimeValue::Array(values))
}

fn build_deploy_sentinels(
    project_root: &Path,
    network_name: &str,
    session: &chain::WalletSession,
    synced: &chain::FacadeState,
) -> Result<crate::contract_args::CallSentinels> {
    use crate::contract_args::{CallSentinels, WalletKeys};
    use moonproof_ledger::serialize::Serializable;

    let zswap = session.wallet.zswap_secret_keys();
    let coin_pk = zswap.coin_public_key().0 .0;
    let enc_pk = {
        let mut buf = Vec::new();
        zswap
            .enc_public_key()
            .serialize(&mut buf)
            .map_err(|e| anyhow!("serializing enc pubkey for sentinel context: {e}"))?;
        let arr: [u8; 32] = buf
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("enc pubkey serialized to {} bytes (expected 32)", buf.len()))?;
        arr
    };

    let cache_path = deployment_cache_path(project_root, network_name);
    let cache = read_cache(&cache_path)?;
    let mut by_net = BTreeMap::new();
    for (name, entry) in &cache.contracts {
        let trimmed = entry.address.trim_start_matches("0x");
        let bytes = hex::decode(trimmed)
            .with_context(|| format!("decoding cached deployment address for `{name}`"))?;
        let arr: [u8; 32] = bytes.as_slice().try_into().map_err(|_| {
            anyhow!(
                "cached deployment address `{}` for `{name}` was {} bytes (expected 32)",
                entry.address,
                bytes.len()
            )
        })?;
        by_net.insert(name.clone(), arr);
    }
    let mut contracts = BTreeMap::new();
    contracts.insert(network_name.to_owned(), by_net);

    Ok(CallSentinels {
        primary: WalletKeys { coin_pk, enc_pk },
        named_wallets: BTreeMap::new(),
        contracts,
        current_network: network_name.to_owned(),
        block_ts_secs: synced.chain_tip_ts().to_secs(),
    })
}

fn new_entropy_rng() -> rand::rngs::StdRng {
    use rand::SeedableRng as _;
    rand::rngs::StdRng::from_entropy()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed_with_args(
        name: &str,
        args: Vec<moonproof_runtime_ir::ir::Argument>,
    ) -> TypedContractIR {
        use moonproof_codegen_core::ContentAddressedManifest;
        use moonproof_runtime_ir::ir::{Constructor, RuntimeIr, StateValue, Statement};
        let runtime_ir = RuntimeIr {
            contracts: Vec::new(),
            schema_version: 1,
            compiler_version: "test".into(),
            language_version: "test".into(),
            runtime_version: "test".into(),
            ledger: Vec::new(),
            witnesses: Vec::new(),
            natives: Vec::new(),
            circuits: Vec::new(),
            descriptors: indexmap::IndexMap::default(),
            constructor: Constructor {
                arguments: args,
                initial_state: StateValue::Null,
                init_ops: Vec::new(),
                register_operations: Vec::new(),
                body: Statement::Noop,
            },
            external_contracts: Vec::new(),
            pure_circuits: Vec::new(),
            frontend: None,
            debug_info: None,
            capabilities: None,
            workflows: Vec::new(),
            privacy: None,
            type_roles: indexmap::IndexMap::new(),
        };
        TypedContractIR {
            contract_name: name.to_owned(),
            project_name: String::new(),
            runtime_ir: std::sync::Arc::new(runtime_ir),
            descriptor_bindings: indexmap::IndexMap::default(),
            manifest: ContentAddressedManifest::default(),
        }
    }

    #[test]
    fn build_constructor_args_returns_null_when_empty() {
        let s = ContractSection::default();
        let typed = typed_with_args("test", Vec::new());
        let sentinels = crate::contract_args::NoSentinels;
        assert_eq!(
            build_constructor_args(&s, &typed, &sentinels).unwrap(),
            moonproof_runtime_ir::RuntimeValue::Null
        );
    }

    #[test]
    fn build_constructor_args_encodes_via_descriptor() {
        use moonproof_runtime_ir::ir::{Argument, IntLit, TypeDescriptor};
        let mut s = ContractSection::default();
        s.constructor_args
            .insert("limit".to_owned(), toml::Value::Integer(1000));
        let typed = typed_with_args(
            "test",
            vec![Argument {
                name: "limit".into(),
                arg_type: TypeDescriptor::Uint {
                    maxval: IntLit::from_u128(u128::from(u64::MAX)),
                    alignment_bytes: None,
                },
            }],
        );
        let sentinels = crate::contract_args::NoSentinels;
        let v = build_constructor_args(&s, &typed, &sentinels).unwrap();
        assert_eq!(v, moonproof_runtime_ir::RuntimeValue::Int(1000));
    }

    #[test]
    fn build_constructor_args_rejects_extras_when_descriptors_empty() {
        let mut s = ContractSection::default();
        s.constructor_args
            .insert("admin".to_owned(), toml::Value::String("0xdead".into()));
        let typed = typed_with_args("test", Vec::new());
        let sentinels = crate::contract_args::NoSentinels;
        assert!(build_constructor_args(&s, &typed, &sentinels).is_err());
    }

    #[test]
    fn build_constructor_args_rejects_missing_arg() {
        use moonproof_runtime_ir::ir::{Argument, TypeDescriptor};
        let s = ContractSection::default();
        let typed = typed_with_args(
            "test",
            vec![Argument {
                name: "missing".into(),
                arg_type: TypeDescriptor::Boolean,
            }],
        );
        let sentinels = crate::contract_args::NoSentinels;
        assert!(build_constructor_args(&s, &typed, &sentinels).is_err());
    }
}
