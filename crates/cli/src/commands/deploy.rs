//! `moonproof deploy` — submit one or more contract deploys to the
//! configured network.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_codegen_core::{load_typed_contract_ir, TypedContractIR};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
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
use moonproof_runtime::IrExecutable;
use moonproof_wallet::TokenType;
use url::Url;

use crate::cli::DeployArgs;
use crate::config::resolver::resolve;
use crate::config::schema::{ContractSection, PrivateStateSection};
use crate::wallet::{chain, private_state as wallet_private_state, unlock as ks_unlock};

const REGISTER_DUST_RETRIES: u32 = 5;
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
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));

    let network = chain::resolve_network(args.network.as_deref())?;
    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        "deploy contract(s) on mainnet",
    )?;

    let mut target_sections = resolve_targets(&cfg.merged.contracts, &args.contracts)?;
    if target_sections.is_empty() {
        println!("no contracts matched — nothing to deploy");
        return Ok(());
    }

    // `--build` compiles each target's `.compact` source first (the
    // compactc step of `moonproof build`). Runs before plan_hash /
    // reconciliation so those see the freshly-emitted artifacts. A
    // target with no `source` (pre-compiled only) is skipped.
    if args.build {
        let ir_source = crate::commands::compactc::resolve_ir_source(
            args.ir_source,
            cfg.merged.toolchain.as_ref(),
        )?;
        for (name, _) in &target_sections {
            let (compiled, up_to_date) = crate::commands::compactc::ensure_outputs(
                &project_root,
                &cfg.merged.contracts,
                Some(name),
                ir_source,
            )
            .with_context(|| format!("compiling `{name}` before deploy (set `--ir-source fork|lift|auto` to choose how runtime-ir.cbor is produced)"))?;
            if compiled > 0 {
                println!("built `{name}` (compactc)");
            } else if up_to_date > 0 {
                println!("`{name}` already up-to-date");
            }
        }
    }

    let cache_path = deployment_cache_path(&project_root, &network.name);

    // `--plan` walks every contract's local inputs, computes
    // hashes + plan_hash + cache_state, emits one JSON object per
    // contract, exits without touching the network. Useful as a CI
    // gate ("would this deploy do anything?") and as the canonical
    // input to `--resume`'s reconciliation check.
    if args.plan {
        let cache = read_cache(&cache_path)?;
        for (name, section) in &target_sections {
            let plan = build_deploy_plan(&project_root, &network.name, name, section, &cache)?;
            println!("{}", serde_json::to_string_pretty(&plan)?);
        }
        return Ok(());
    }

    if args.dry_run {
        for (name, section) in &target_sections {
            let contract_dir = contract_output_dir(&project_root, name, section);
            println!(
                "[dry-run] would deploy `{name}` from {} to network `{}`",
                contract_dir.display(),
                network.name
            );
        }
        return Ok(());
    }

    // `--resume` filters targets to those that are not yet completed
    // in the journal. Anything missing from the journal is left in —
    // resuming a partial run also picks up newly-added contracts.
    if args.resume {
        let cache = read_cache(&cache_path)?;
        target_sections.retain(|(name, _)| match cache.journal.get(name) {
            Some(j) => j.state != JournalState::Completed,
            None => true,
        });
        if target_sections.is_empty() {
            println!("nothing to resume — every requested contract is already `completed`");
            return Ok(());
        }
    }

    // Reconciliation pre-flight. Walks every target's local plan
    // against the cache, bails before unlocking the keystore /
    // touching the network when a hash diverged without --force.
    // Same check `deploy_one` performs internally; surfacing it here
    // means a stale-cache run aborts in milliseconds instead of after
    // a docker harness wait.
    if !args.force {
        let cache = read_cache(&cache_path)?;
        for (name, section) in &target_sections {
            let plan = build_deploy_plan(&project_root, &network.name, name, section, &cache)
                .with_context(|| format!("planning {name}"))?;
            if plan.cache_state == PlanCacheState::Diverged {
                bail!(
                    "{name}: deployed at {} but local inputs diverged \
                     (runtime_ir or keys hash changed); \
                     re-run with `--force` to redeploy under the new hashes",
                    plan.cached_address.unwrap_or_default()
                );
            }
        }
    }

    // Keystore + node + sync.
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

    // Per-contract deploy.
    let mut report = DeployReport::default();
    for (name, section) in &target_sections {
        let outcome = deploy_one(
            &project_root,
            name,
            section,
            &session,
            &synced,
            &cache_path,
            &args,
            private_state_cfg.as_ref(),
        )
        .await;
        match outcome {
            Ok(o) => {
                emit_line(name, &o, args.json);
                report.results.push((name.clone(), o));
            }
            Err(e) => {
                emit_failure_line(name, &e, args.json);
                report.failed.push((name.clone(), format!("{e:#}")));
            }
        }
    }

    if !report.failed.is_empty() {
        bail!(
            "{} contract(s) failed: {}",
            report.failed.len(),
            report
                .failed
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(())
}

#[derive(Debug, Default)]
struct DeployReport {
    results: Vec<(String, ContractOutcome)>,
    failed: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
enum ContractOutcome {
    AlreadyDeployed { address: String, cached: bool },
    Deployed { address: String, tx_hash: String },
    DeployedIncremental {
        address: String,
        tx_hash: String,
        maintenance_passes: usize,
        circuits: usize,
    },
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
                println!("{name}: already deployed at {address} ({src})");
            }
            ContractOutcome::Deployed { address, tx_hash } => {
                println!(
                    "{name}: deployed at {address} (tx 0x{})",
                    tx_hash.trim_start_matches("0x")
                );
            }
            ContractOutcome::DeployedIncremental {
                address,
                tx_hash,
                maintenance_passes,
                circuits,
            } => {
                println!(
                    "{name}: deployed at {address} across {} transaction(s) — \
                     {circuits} circuit(s), 1 deploy (tx 0x{}) + {maintenance_passes} \
                     maintenance pass(es)",
                    maintenance_passes + 1,
                    tx_hash.trim_start_matches("0x"),
                );
            }
        }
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
        eprintln!("{name}: {err:#}");
    }
}

#[allow(clippy::too_many_arguments)]
async fn deploy_one(
    project_root: &Path,
    name: &str,
    section: &ContractSection,
    session: &chain::WalletSession,
    synced: &chain::FacadeState,
    cache_path: &Path,
    args: &DeployArgs,
    private_state_cfg: Option<&PrivateStateSection>,
) -> Result<ContractOutcome> {
    let contract_dir = contract_output_dir(project_root, name, section);
    if !contract_dir.exists() {
        bail!(
            "contract output dir not found at {} — run `moonproof build` first",
            contract_dir.display()
        );
    }
    let typed = load_typed_contract_ir(name, &contract_dir)
        .with_context(|| format!("loading typed IR for `{name}`"))?;
    let ir_path = locate_runtime_ir(&contract_dir);
    let runtime_ir_hash = sha256_file(&ir_path)?;
    let manifest_hash = sha256_dir(&contract_dir.join("keys"))?;
    let raw_args = raw_constructor_args_json(section)?;
    let plan_hash = compute_plan_hash(
        &session.network.name,
        &runtime_ir_hash,
        &manifest_hash,
        &raw_args,
    );

    // Cache + journal lookup. Three reconciliation cases:
    //   1. Cache hit, hashes match → skip (idempotent re-run).
    //   2. Cache hit, hashes diverged → bail with typed error
    //      pointing at `--force`. Silent re-deploy is the footgun
    //      every CI war story warns against.
    //   3. No cache hit, journal records a prior failure with a
    //      different plan_hash → bail with the same `--force` ask
    //      so a "fix the args, retry" workflow doesn't accidentally
    //      lose track of the original attempt.
    let cache = read_cache(cache_path)?;
    if !args.force {
        if let Some(existing) = cache.contracts.get(name) {
            if existing.runtime_ir_hash == runtime_ir_hash
                && existing.manifest_hash == manifest_hash
            {
                return Ok(ContractOutcome::AlreadyDeployed {
                    address: existing.address.clone(),
                    cached: true,
                });
            } else {
                bail!(
                    "{name}: deployed at {} but local inputs diverged (runtime_ir or keys hash changed); \
                     re-run with `--force` to redeploy under the new hashes",
                    existing.address
                );
            }
        }
        if let Some(j) = cache.journal.get(name) {
            if j.state == JournalState::Failed && j.plan_hash != plan_hash {
                bail!(
                    "{name}: prior attempt failed under a different plan_hash ({}); \
                     re-run with `--force` to discard the old journal entry and submit fresh",
                    &j.plan_hash[..8.min(j.plan_hash.len())]
                );
            }
        }
    }

    let started_at = chrono::Utc::now().to_rfc3339();
    write_journal(
        cache_path,
        name,
        JournalEntry {
            state: JournalState::InFlight,
            plan_hash: plan_hash.clone(),
            started_at: started_at.clone(),
            finished_at: None,
            retry_count: 0,
            last_step: Some("build-providers".to_owned()),
            last_error: None,
        },
    )?;

    // Build providers + executable.
    let providers =
        build_providers(session, &contract_dir, project_root, private_state_cfg).await?;
    let sentinels = build_deploy_sentinels(project_root, &session.network.name, session, synced)?;
    let constructor_args = build_constructor_args(section, &typed, &sentinels)?;
    let executable = Arc::new(
        IrExecutable::from_path(&ir_path, Arc::new(moonproof_runtime::NoWitnesses))
            .with_context(|| format!("loading IrExecutable for `{name}`"))?,
    );
    let planned = load_planned_circuits(&typed, &providers).await?;
    let executable = attach_verifier_keys(executable, &planned)?;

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
    let budget = TransactionBudget::new(&ledger_parameters, max_tx_bytes);

    // ── Incremental deploy ──────────────────────────────────────────
    // Split the contract across a deploy + maintenance transactions.
    if args.incremental {
        let pass_fees = CliPassFees { session };
        let opts = IncrementalDeployOptions {
            deploy: deploy_opts,
            circuits: planned,
            max_tx_bytes,
            ledger_parameters,
            network_id: session.network.network_id.to_string(),
            pass_fees: &pass_fees,
            sync_timeout: Duration::from_secs(180),
        };
        let mut rng = rand::rngs::StdRng::from_entropy_compat();
        match deploy_contract_incremental(&mut rng, executable, providers, opts).await {
            Ok(outcome) => {
                let address = moonproof_runtime::state::contract_address_to_hex(
                    outcome.contract.contract_address(),
                );
                let tx_hash = outcome.contract.finalized_deploy_tx().tx_hash.0.clone();
                update_cache(
                    cache_path,
                    name,
                    DeploymentEntry {
                        address: address.clone(),
                        tx_hash: tx_hash.clone(),
                        runtime_ir_hash: runtime_ir_hash.clone(),
                        manifest_hash: manifest_hash.clone(),
                    },
                )?;
                write_journal(
                    cache_path,
                    name,
                    JournalEntry {
                        state: JournalState::Completed,
                        plan_hash: plan_hash.clone(),
                        started_at: started_at.clone(),
                        finished_at: Some(chrono::Utc::now().to_rfc3339()),
                        retry_count: 0,
                        last_step: Some("incremental-deploy".to_owned()),
                        last_error: None,
                    },
                )?;
                return Ok(ContractOutcome::DeployedIncremental {
                    address,
                    tx_hash,
                    maintenance_passes: outcome.maintenance_passes.len(),
                    circuits: outcome.plan.total_circuits(),
                });
            }
            Err(e) => {
                write_journal(
                    cache_path,
                    name,
                    JournalEntry {
                        state: JournalState::Failed,
                        plan_hash: plan_hash.clone(),
                        started_at: started_at.clone(),
                        finished_at: Some(chrono::Utc::now().to_rfc3339()),
                        retry_count: 0,
                        last_step: Some("incremental-deploy".to_owned()),
                        last_error: Some(format!("{e}")),
                    },
                )?;
                return Err(anyhow!(e)).with_context(|| {
                    format!("incremental deploy of `{name}` failed (re-run with --incremental to resume; already-installed circuits are skipped)")
                });
            }
        }
    }

    // ── Single-shot oversize guard ──────────────────────────────────
    // Before attempting a one-transaction deploy, measure it as the
    // node will price it. If it would exceed the per-transaction limits,
    // stop with a hint to use --incremental rather than submit a doomed
    // transaction.
    {
        let mut rng = rand::rngs::StdRng::from_entropy_compat();
        let single_shot = measure_deploy_tx(
            &mut rng,
            executable.as_ref(),
            &providers,
            &deploy_opts,
            None,
            &ledger_parameters,
        )
        .await
        .with_context(|| format!("measuring single-shot deploy for `{name}`"))?;
        if let Some(excess) = budget.excess(&single_shot) {
            let mut rng = rand::rngs::StdRng::from_entropy_compat();
            let plan = plan_deploy(
                &mut rng,
                executable.as_ref(),
                &providers,
                &deploy_opts,
                &planned,
                &budget,
                &ledger_parameters,
            )
            .await
            .with_context(|| format!("planning incremental deploy for `{name}`"))?;
            write_journal(
                cache_path,
                name,
                JournalEntry {
                    state: JournalState::Failed,
                    plan_hash: plan_hash.clone(),
                    started_at: started_at.clone(),
                    finished_at: Some(chrono::Utc::now().to_rfc3339()),
                    retry_count: 0,
                    last_step: Some("oversize-precheck".to_owned()),
                    last_error: Some("deploy exceeds the per-transaction limits".to_owned()),
                },
            )?;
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
    }

    // Submit with dust-accrual retry.
    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 0..=REGISTER_DUST_RETRIES {
        let mut rng = rand::rngs::StdRng::from_entropy_compat();
        match deploy_contract(
            &mut rng,
            executable.clone(),
            providers.clone(),
            DeployOptions {
                constructor_args: deploy_opts.constructor_args.clone(),
                initial_private_state: deploy_opts.initial_private_state.clone(),
                signing_key: deploy_opts.signing_key.clone(),
                additional_coin_enc_public_key_mappings: deploy_opts
                    .additional_coin_enc_public_key_mappings
                    .clone(),
                current_time: deploy_opts.current_time,
                network_id: deploy_opts.network_id.clone(),
                persistent_state: None,
                fee_balancing: deploy_opts.fee_balancing.clone(),
                register_circuits: deploy_opts.register_circuits.clone(),
            },
        )
        .await
        {
            Ok(deployed) => {
                let address = moonproof_runtime::state::contract_address_to_hex(
                    deployed.contract_address(),
                );
                // Inner string is the indexer-resolvable hash; the
                // `{:?}` Debug form wrapped it in `TransactionHash("…")`.
                let tx_hash = deployed.finalized_deploy_tx().tx_hash.0.clone();
                let _ = args.wait;
                update_cache(
                    cache_path,
                    name,
                    DeploymentEntry {
                        address: address.clone(),
                        tx_hash: tx_hash.clone(),
                        runtime_ir_hash: runtime_ir_hash.clone(),
                        manifest_hash: manifest_hash.clone(),
                    },
                )?;
                write_journal(
                    cache_path,
                    name,
                    JournalEntry {
                        state: JournalState::Completed,
                        plan_hash: plan_hash.clone(),
                        started_at: started_at.clone(),
                        finished_at: Some(chrono::Utc::now().to_rfc3339()),
                        retry_count: attempt,
                        last_step: Some("submit-deploy".to_owned()),
                        last_error: None,
                    },
                )?;
                return Ok(ContractOutcome::Deployed { address, tx_hash });
            }
            Err(e) => {
                let msg = format!("{e}");
                if attempt < REGISTER_DUST_RETRIES && msg.to_lowercase().contains("dust") {
                    eprintln!(
                        "  dust-accrual race on attempt {}/{REGISTER_DUST_RETRIES} for `{name}`; retrying in {}s",
                        attempt + 1,
                        REGISTER_DUST_BACKOFF.as_secs(),
                    );
                    write_journal(
                        cache_path,
                        name,
                        JournalEntry {
                            state: JournalState::InFlight,
                            plan_hash: plan_hash.clone(),
                            started_at: started_at.clone(),
                            finished_at: None,
                            retry_count: attempt + 1,
                            last_step: Some("dust-accrual-retry".to_owned()),
                            last_error: Some(msg.clone()),
                        },
                    )?;
                    tokio::time::sleep(REGISTER_DUST_BACKOFF).await;
                    last_err = Some(anyhow!(e));
                    continue;
                }
                write_journal(
                    cache_path,
                    name,
                    JournalEntry {
                        state: JournalState::Failed,
                        plan_hash: plan_hash.clone(),
                        started_at: started_at.clone(),
                        finished_at: Some(chrono::Utc::now().to_rfc3339()),
                        retry_count: attempt,
                        last_step: Some("submit-deploy".to_owned()),
                        last_error: Some(msg),
                    },
                )?;
                return Err(anyhow!(e));
            }
        }
    }
    let err_msg = last_err
        .as_ref()
        .map(|e| format!("{e:#}"))
        .unwrap_or_else(|| "deploy retries exhausted".to_owned());
    write_journal(
        cache_path,
        name,
        JournalEntry {
            state: JournalState::Failed,
            plan_hash: plan_hash.clone(),
            started_at,
            finished_at: Some(chrono::Utc::now().to_rfc3339()),
            retry_count: REGISTER_DUST_RETRIES,
            last_step: Some("dust-accrual-retry-exhausted".to_owned()),
            last_error: Some(err_msg.clone()),
        },
    )?;
    Err(last_err.unwrap_or_else(|| anyhow!("deploy retries exhausted")))
}

/// Compose a `ContractProviders` bundle from the synced wallet
/// session.  ZkConfig points at the contract's compactc output dir
/// (where `keys/<circuit>.{prover,verifier}` live).
///
/// `private_state_cfg` and `project_root` drive the disk-backed
/// private-state provider lookup. Pass `None` for `private_state_cfg`
/// to fall back to the legacy in-memory provider; the same effect can
/// be achieved with `[private_state] disabled = true` in the project
/// config.
pub(crate) async fn build_providers(
    session: &chain::WalletSession,
    contract_dir: &Path,
    project_root: &Path,
    private_state_cfg: Option<&PrivateStateSection>,
) -> Result<Arc<ErasedProviders>> {
    let private_state = wallet_private_state::build(project_root, private_state_cfg, session)?;
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&session.network.indexer_http)
            .map_err(|e| anyhow!("build IndexerPublicDataProvider: {e}"))?,
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(contract_dir.to_path_buf()));
    let prover_engine =
        Arc::new(ProverEngine::from_env().context("init ProverEngine (MIDNIGHT_DATA_DIR)")?);
    let proof = Arc::new(
        InProcessProofProvider::new(EngineProvingProvider::new(prover_engine))
            .with_zk_config(zk_config.clone()),
    );

    let zswap = session.wallet.zswap_secret_keys();
    let coin_pk = CoinPublicKey(zswap.coin_public_key().0 .0);
    let enc_pk = encode_enc_pk(&zswap)?;
    let wallet_provider = Arc::new(FacadeWalletProvider::new(coin_pk, enc_pk));

    let _node_url = Url::parse(&session.network.node_ws).context("parsing node WebSocket URL")?;
    let midnight = Arc::new(NodeClientMidnightProvider::new(session.node.clone()));

    Ok(Arc::new(
        ErasedProviders::builder()
            .private_state(private_state)
            .public_data(public_data)
            .zk_config(zk_config)
            .proof(proof)
            .wallet(wallet_provider)
            .midnight(midnight)
            .build(),
    ))
}

/// Load every provable circuit's verifier key from the contract's
/// `keys/` dir, paired with its id. Drives both the executable's
/// verifier-key table and the incremental planner (key sizes).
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

/// Attach the loaded verifier keys to the executable so its deploy
/// embeds them (or the subset an incremental deploy registers).
fn attach_verifier_keys(
    exec: Arc<IrExecutable<moonproof_runtime::NoWitnesses>>,
    planned: &[PlannedCircuit],
) -> Result<Arc<IrExecutable<moonproof_runtime::NoWitnesses>>> {
    let keys: std::collections::HashMap<String, VerifierKey> = planned
        .iter()
        .map(|c| (c.id.as_str().to_owned(), c.vk.clone()))
        .collect();
    let exec_with_keys = Arc::try_unwrap(exec)
        .map(|e| e.with_verifier_keys(keys.clone()))
        .unwrap_or_else(|arc| {
            // Already shared — re-build by re-loading.  Cheap, IR
            // already in memory.
            (*arc).clone_with_verifier_keys(keys)
        });
    Ok(Arc::new(exec_with_keys))
}

/// Fee source for incremental maintenance passes. Re-syncs the wallet
/// before each pass so the returned dust reflects prior passes' spends
/// (reusing one snapshot would double-spend).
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

pub(crate) fn contract_output_dir(
    project_root: &Path,
    name: &str,
    section: &ContractSection,
) -> PathBuf {
    if let Some(d) = &section.output_dir {
        return project_root.join(d);
    }
    moonproof_config::paths::managed_dir(project_root, name)
}

/// Resolve which contracts to deploy and order them so dependencies
/// land before their dependents. When `requested` is empty, deploy
/// every contract. Otherwise, deploy the requested set plus the
/// transitive closure of their `depends_on` chain — deploying a
/// dependent without its deps would fail at call time.
fn resolve_targets(
    all: &BTreeMap<String, ContractSection>,
    requested: &[String],
) -> Result<Vec<(String, ContractSection)>> {
    // First: error early on unknown explicit names so the user gets a
    // typo report instead of a silent skip.
    for n in requested {
        if !all.contains_key(n) {
            bail!("contract `{n}` is not declared in [contracts.*] of moonproof.toml");
        }
    }

    // Validate every declared depends_on resolves to a sibling — same
    // check whether the user requested a specific subset or all. A
    // missing dep is always a config bug; never wait until a partial
    // deploy to surface it.
    for (name, s) in all {
        for dep in &s.depends_on {
            if !all.contains_key(dep) {
                bail!(
                    "contract `{name}` depends_on unknown contract `{dep}` (no \
                     [contracts.{dep}] section in moonproof.toml)",
                );
            }
        }
    }

    // Wanted set: explicit list expanded via depends_on closure, or
    // every contract when no explicit list.
    let mut wanted: std::collections::BTreeSet<String> = if requested.is_empty() {
        all.keys().cloned().collect()
    } else {
        let mut out = std::collections::BTreeSet::new();
        let mut stack: Vec<String> = requested.to_vec();
        while let Some(n) = stack.pop() {
            if !out.insert(n.clone()) {
                continue;
            }
            if let Some(s) = all.get(&n) {
                for dep in &s.depends_on {
                    if all.contains_key(dep) {
                        stack.push(dep.clone());
                    } else {
                        bail!(
                            "contract `{n}` depends_on unknown contract `{dep}` (no \
                             [contracts.{dep}] section in moonproof.toml)",
                        );
                    }
                }
            }
        }
        out
    };

    // Build a synthetic Config with only the wanted contracts so we
    // can reuse moonproof_config's topo sort. Cheap — clones only the
    // relevant ContractSections.
    let mut sub = moonproof_config::schema::Config::default();
    for name in &wanted {
        sub.contracts.insert(name.clone(), all[name].clone());
    }
    let order = moonproof_config::contracts_graph::topological_order(&sub).map_err(|e| {
        anyhow!("contract dependency graph error: {e}")
    })?;

    // Drop names we don't want (defensive; topological_order returns
    // exactly the wanted set since `sub` only contains them).
    wanted.retain(|n| order.contains(n));
    let _ = wanted;

    Ok(order
        .into_iter()
        .map(|n| (n.clone(), all[&n].clone()))
        .collect())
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
    let native = TokenType::new("native");
    let night_avail = synced.unshielded.available_balance(&native);
    if night_avail == 0 {
        bail!(
            "deployer wallet has 0 NIGHT at {} — run `moonproof faucet --wallet <name>` (localdev) \
             or fund via the testnet faucet first",
            session.wallet.bech32_address
        );
    }
    let dust_avail = moonproof_wallet::dust_wallet_balance(&synced.dust, synced.chain_tip_ts());
    if dust_avail == 0 {
        bail!(
            "deployer wallet has 0 DUST — run `moonproof wallet register-dust --wallet <name>` \
             and re-try once the balance accrues",
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Constructor args (toml::Value -> serde_json::Value)
// ---------------------------------------------------------------------------

fn build_constructor_args(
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

/// Build the sentinel resolver for `moonproof deploy` — same shape
/// as the one `contract call` uses, minus the per-network deployment
/// cache pre-load (deploy is itself populating the cache).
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

fn toml_to_json(v: &toml::Value) -> Result<serde_json::Value> {
    use serde_json::Value as J;
    Ok(match v {
        toml::Value::String(s) => J::String(s.clone()),
        toml::Value::Integer(i) => J::Number((*i).into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(J::Number)
            .unwrap_or(J::Null),
        toml::Value::Boolean(b) => J::Bool(*b),
        toml::Value::Datetime(d) => J::String(d.to_string()),
        toml::Value::Array(arr) => J::Array(arr.iter().map(toml_to_json).collect::<Result<_>>()?),
        toml::Value::Table(t) => {
            let mut m = serde_json::Map::with_capacity(t.len());
            for (k, v) in t {
                m.insert(k.clone(), toml_to_json(v)?);
            }
            J::Object(m)
        }
    })
}

/// Direct `toml::Value` → [`moonproof_runtime_ir::RuntimeValue`]
/// conversion used by [`build_constructor_args`]. Skips the
/// `serde_json::Value` intermediate the CLI used to thread through
/// the encoder. Floats — Compact has no float type — surface as
/// strings so the encoder's typed coercion can decide what to do
/// with them, matching the behaviour of `From<JsonValue> for
/// RuntimeValue` for `Number(f64)`.
fn toml_to_runtime(v: &toml::Value) -> Result<moonproof_runtime_ir::RuntimeValue> {
    use moonproof_runtime_ir::RuntimeValue as R;
    Ok(match v {
        toml::Value::String(s) => R::String(s.clone()),
        toml::Value::Integer(i) => R::Int(i128::from(*i)),
        toml::Value::Float(f) => R::String(format!("{f}")),
        toml::Value::Boolean(b) => R::Bool(*b),
        toml::Value::Datetime(d) => R::String(d.to_string()),
        toml::Value::Array(arr) => {
            R::Array(arr.iter().map(toml_to_runtime).collect::<Result<_>>()?)
        }
        toml::Value::Table(t) => {
            let mut m = std::collections::BTreeMap::new();
            for (k, v) in t {
                m.insert(k.clone(), toml_to_runtime(v)?);
            }
            R::Object(m)
        }
    })
}

// ---------------------------------------------------------------------------
// .moonproof/deployments/<network>.toml cache
//
// Types + read/write helpers live in `moonproof_session::deployments`
// — shared by CLI deploy, REPL deploy host fn, and any future surface
// that touches the cache. Re-exported here so the rest of this file
// can keep its internal `pub(crate)` references without prefix churn.
// ---------------------------------------------------------------------------

pub(crate) use moonproof_session::deployments::{
    compute_plan_hash, deployment_cache_path, read_cache, update_cache, write_journal,
    DeploymentCache, DeploymentEntry, JournalEntry, JournalState,
};

/// Resolve the location of `runtime-ir.cbor` — accept compactc's
/// nested `compiler/runtime-ir.cbor` layout as well as the
/// fixture-style flat layout.
pub(crate) fn locate_runtime_ir(contract_dir: &Path) -> PathBuf {
    let nested = contract_dir.join("compiler").join("runtime-ir.cbor");
    if nested.exists() {
        return nested;
    }
    contract_dir.join("runtime-ir.cbor")
}

/// Snapshot of a single contract's deploy plan. Emitted as JSON by
/// `moonproof deploy --plan` for CI gating; the same struct drives the
/// reconciliation check inside `deploy_one`.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct DeployPlan {
    pub name: String,
    pub network: String,
    pub contract_dir: PathBuf,
    pub runtime_ir_path: PathBuf,
    pub runtime_ir_hash: String,
    pub manifest_hash: String,
    pub constructor_args: serde_json::Value,
    pub plan_hash: String,
    pub cached_address: Option<String>,
    pub cache_state: PlanCacheState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum PlanCacheState {
    /// No prior deployment recorded.
    Fresh,
    /// Cache hit; runtime_ir + manifest hashes match → would skip.
    UpToDate,
    /// Cache hit but inputs diverged → `--force` required to redeploy.
    Diverged,
}

/// Raw, un-resolved constructor args. Used for plan_hash so the same
/// project produces the same hash across runs without needing the
/// wallet/sentinels available — `@wallet` stays `@wallet` here, the
/// resolved bytes only matter at submission time.
pub(crate) fn raw_constructor_args_json(section: &ContractSection) -> Result<serde_json::Value> {
    if section.constructor_args.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    let mut map = serde_json::Map::new();
    for (k, v) in &section.constructor_args {
        map.insert(k.clone(), toml_to_json(v)?);
    }
    Ok(serde_json::Value::Object(map))
}

pub(crate) fn build_deploy_plan(
    project_root: &Path,
    network: &str,
    name: &str,
    section: &ContractSection,
    cache: &DeploymentCache,
) -> Result<DeployPlan> {
    let contract_dir = contract_output_dir(project_root, name, section);
    if !contract_dir.exists() {
        bail!(
            "contract output dir not found at {} — run `moonproof build` first",
            contract_dir.display()
        );
    }
    let ir_path = locate_runtime_ir(&contract_dir);
    let runtime_ir_hash = sha256_file(&ir_path)?;
    let manifest_hash = sha256_dir(&contract_dir.join("keys"))?;
    let constructor_args = raw_constructor_args_json(section)?;
    let plan_hash = compute_plan_hash(network, &runtime_ir_hash, &manifest_hash, &constructor_args);
    let (cached_address, cache_state) = match cache.contracts.get(name) {
        Some(e) if e.runtime_ir_hash == runtime_ir_hash && e.manifest_hash == manifest_hash => {
            (Some(e.address.clone()), PlanCacheState::UpToDate)
        }
        Some(e) => (Some(e.address.clone()), PlanCacheState::Diverged),
        None => (None, PlanCacheState::Fresh),
    };
    Ok(DeployPlan {
        name: name.to_owned(),
        network: network.to_owned(),
        contract_dir,
        runtime_ir_path: ir_path,
        runtime_ir_hash,
        manifest_hash,
        constructor_args,
        plan_hash,
        cached_address,
        cache_state,
    })
}

// ---------------------------------------------------------------------------
// Hashing helpers — identify whether the local artifacts match the
// last-deployed-from set.
// ---------------------------------------------------------------------------

fn sha256_file(path: &Path) -> Result<String> {
    moonproof_utils::sha256_file_hex(path)
        .with_context(|| format!("reading {}", path.display()))
}

fn sha256_dir(path: &Path) -> Result<String> {
    moonproof_utils::sha256_dir(path).with_context(|| format!("hashing {}", path.display()))
}

// ---------------------------------------------------------------------------
// rand StdRng compat — older rand's `from_entropy` is the right
// constructor on the version pinned by midnight crates.
// ---------------------------------------------------------------------------

trait StdRngExt: Sized {
    fn from_entropy_compat() -> Self;
}

impl StdRngExt for rand::rngs::StdRng {
    fn from_entropy_compat() -> Self {
        use rand::SeedableRng;
        rand::rngs::StdRng::from_entropy()
    }
}

// ---------------------------------------------------------------------------
// IrExecutable cloning helper.
// ---------------------------------------------------------------------------

trait IrExecutableExt {
    fn clone_with_verifier_keys(
        &self,
        keys: std::collections::HashMap<String, moonproof_contracts::types::VerifierKey>,
    ) -> Self;
}

impl IrExecutableExt for IrExecutable<moonproof_runtime::NoWitnesses> {
    fn clone_with_verifier_keys(
        &self,
        keys: std::collections::HashMap<String, moonproof_contracts::types::VerifierKey>,
    ) -> Self {
        // IrExecutable doesn't expose a clone — re-build from the
        // already-loaded IR by serialising and reloading is too
        // heavy.  Instead the deploy path below holds the unique
        // executable Arc, so the `try_unwrap` branch always
        // succeeds in practice; this fallback is only reached if a
        // future refactor shares the Arc.
        let _ = keys;
        unreachable!(
            "IrExecutable Arc was already shared before deploy could attach verifier keys; \
             this is a programming error in commands::deploy"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section_with_deps(deps: &[&str]) -> ContractSection {
        ContractSection {
            depends_on: deps.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn resolve_targets_topo_sorts_full_set() {
        let mut all: BTreeMap<String, ContractSection> = BTreeMap::new();
        all.insert("router".into(), section_with_deps(&["market", "token"]));
        all.insert("market".into(), section_with_deps(&["token"]));
        all.insert("token".into(), section_with_deps(&[]));
        let order = resolve_targets(&all, &[]).unwrap();
        let names: Vec<&str> = order.iter().map(|(n, _)| n.as_str()).collect();
        let token_idx = names.iter().position(|n| *n == "token").unwrap();
        let market_idx = names.iter().position(|n| *n == "market").unwrap();
        let router_idx = names.iter().position(|n| *n == "router").unwrap();
        assert!(token_idx < market_idx);
        assert!(market_idx < router_idx);
    }

    #[test]
    fn resolve_targets_pulls_in_transitive_deps_for_explicit_request() {
        let mut all: BTreeMap<String, ContractSection> = BTreeMap::new();
        all.insert("token".into(), section_with_deps(&[]));
        all.insert("market".into(), section_with_deps(&["token"]));
        all.insert("router".into(), section_with_deps(&["market"]));
        // Request only `router` — `token` + `market` should pull in.
        let order = resolve_targets(&all, &["router".to_string()]).unwrap();
        let names: Vec<&str> = order.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["token", "market", "router"]);
    }

    #[test]
    fn resolve_targets_errors_on_unknown_explicit_name() {
        let all: BTreeMap<String, ContractSection> = BTreeMap::new();
        let err = resolve_targets(&all, &["ghost".to_string()]).unwrap_err();
        assert!(format!("{err}").contains("ghost"));
    }

    #[test]
    fn resolve_targets_errors_on_missing_dep() {
        let mut all: BTreeMap<String, ContractSection> = BTreeMap::new();
        all.insert("market".into(), section_with_deps(&["ghost"]));
        let err = resolve_targets(&all, &[]).unwrap_err();
        assert!(format!("{err}").contains("ghost"));
    }

    #[test]
    fn resolve_targets_errors_on_dependency_cycle() {
        let mut all: BTreeMap<String, ContractSection> = BTreeMap::new();
        all.insert("a".into(), section_with_deps(&["b"]));
        all.insert("b".into(), section_with_deps(&["a"]));
        let err = resolve_targets(&all, &[]).unwrap_err();
        assert!(format!("{err}").to_lowercase().contains("cycle"));
    }

    #[test]
    fn toml_to_json_handles_primitives() {
        let v = toml::Value::Integer(42);
        assert_eq!(toml_to_json(&v).unwrap(), serde_json::json!(42));
        let v = toml::Value::Boolean(true);
        assert_eq!(toml_to_json(&v).unwrap(), serde_json::json!(true));
        let v = toml::Value::String("hi".into());
        assert_eq!(toml_to_json(&v).unwrap(), serde_json::json!("hi"));
    }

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
            descriptors: Default::default(),
            constructor: Constructor {
                arguments: args,
                initial_state: StateValue::Null,
                init_ops: Vec::new(),
                register_operations: Vec::new(),
                body: Statement::Noop,
            },
            external_contracts: Vec::new(),
            pure_circuits: Vec::new(),
        };
        TypedContractIR {
            contract_name: name.to_owned(),
            project_name: String::new(),
            runtime_ir: std::sync::Arc::new(runtime_ir),
            descriptor_bindings: Default::default(),
            manifest: ContentAddressedManifest::default(),
        }
    }

    #[test]
    fn build_constructor_args_returns_null_when_empty() {
        let s = ContractSection::default();
        assert!(s.constructor_args.is_empty());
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

    #[test]
    fn cache_round_trips_through_toml() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("cache.toml");
        update_cache(
            &p,
            "counter",
            DeploymentEntry {
                address: "0x1234".into(),
                tx_hash: "0xabcd".into(),
                runtime_ir_hash: "ir".into(),
                manifest_hash: "mf".into(),
            },
        )
        .unwrap();
        let c = read_cache(&p).unwrap();
        assert_eq!(c.contracts["counter"].address, "0x1234");
    }

    #[test]
    fn journal_round_trips_through_toml_alongside_contracts() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path().join("cache.toml");
        update_cache(
            &p,
            "counter",
            DeploymentEntry {
                address: "0x1234".into(),
                tx_hash: "0xabcd".into(),
                runtime_ir_hash: "ir".into(),
                manifest_hash: "mf".into(),
            },
        )
        .unwrap();
        write_journal(
            &p,
            "counter",
            JournalEntry {
                state: JournalState::Completed,
                plan_hash: "plan".into(),
                started_at: "2026-05-03T10:00:00Z".into(),
                finished_at: Some("2026-05-03T10:00:30Z".into()),
                retry_count: 1,
                last_step: Some("submit-deploy".into()),
                last_error: None,
            },
        )
        .unwrap();
        let c = read_cache(&p).unwrap();
        assert_eq!(c.contracts["counter"].address, "0x1234");
        assert_eq!(c.journal["counter"].state, JournalState::Completed);
        assert_eq!(c.journal["counter"].plan_hash, "plan");
        assert_eq!(c.journal["counter"].retry_count, 1);
    }

    #[test]
    fn plan_hash_stable_across_input_orders() {
        let h1 = compute_plan_hash("localdev", "ir", "mf", &serde_json::json!({"a": 1, "b": 2}));
        let h2 = compute_plan_hash("localdev", "ir", "mf", &serde_json::json!({"a": 1, "b": 2}));
        assert_eq!(h1, h2);
        // Diverged inputs produce a different hash so reconciliation
        // can spot drift between runs.
        let h3 = compute_plan_hash("localdev", "ir", "mf2", &serde_json::json!({"a": 1, "b": 2}));
        assert_ne!(h1, h3);
        let h4 = compute_plan_hash("localdev", "ir", "mf", &serde_json::json!({"a": 9}));
        assert_ne!(h1, h4);
        let h5 = compute_plan_hash("testnet", "ir", "mf", &serde_json::json!({"a": 1, "b": 2}));
        assert_ne!(h1, h5);
    }

    #[test]
    fn raw_constructor_args_returns_null_for_empty_section() {
        let s = ContractSection::default();
        assert_eq!(raw_constructor_args_json(&s).unwrap(), serde_json::Value::Null);
    }

    #[test]
    fn raw_constructor_args_carries_unresolved_sentinels() {
        // `@wallet` etc. stay symbolic in the raw JSON so the plan
        // hash stays stable without touching the wallet provider.
        let mut s = ContractSection::default();
        s.constructor_args
            .insert("admin".into(), toml::Value::String("@wallet".into()));
        let v = raw_constructor_args_json(&s).unwrap();
        assert_eq!(v, serde_json::json!({"admin": "@wallet"}));
    }

    #[test]
    fn build_deploy_plan_marks_diverged_on_hash_drift() {
        let dir = tempfile::TempDir::new().unwrap();
        let project = dir.path();
        let contract_dir = project.join("managed").join("widget");
        std::fs::create_dir_all(contract_dir.join("keys")).unwrap();
        std::fs::write(contract_dir.join("runtime-ir.cbor"), b"v1-bytes").unwrap();
        std::fs::write(contract_dir.join("keys").join("k.verifier"), b"vk").unwrap();

        // Pre-populate a cache entry with a stale ir_hash to trigger
        // the diverged branch.
        let cache = DeploymentCache {
            contracts: BTreeMap::from([(
                "widget".into(),
                DeploymentEntry {
                    address: "0xstale".into(),
                    tx_hash: "0xtx".into(),
                    runtime_ir_hash: "stale-ir".into(),
                    manifest_hash: "stale-mf".into(),
                },
            )]),
            journal: BTreeMap::new(),
        };
        let section = ContractSection {
            output_dir: Some("managed/widget".into()),
            ..ContractSection::default()
        };
        let plan = build_deploy_plan(project, "localdev", "widget", &section, &cache).unwrap();
        assert_eq!(plan.cache_state, PlanCacheState::Diverged);
        assert_eq!(plan.cached_address.as_deref(), Some("0xstale"));
    }

    #[test]
    fn build_deploy_plan_marks_up_to_date_when_hashes_match() {
        let dir = tempfile::TempDir::new().unwrap();
        let project = dir.path();
        let contract_dir = project.join("managed").join("widget");
        std::fs::create_dir_all(contract_dir.join("keys")).unwrap();
        std::fs::write(contract_dir.join("runtime-ir.cbor"), b"v1-bytes").unwrap();
        std::fs::write(contract_dir.join("keys").join("k.verifier"), b"vk").unwrap();

        // Compute the actual hashes the plan uses, then store them as
        // a "matching" cache entry.
        let section = ContractSection {
            output_dir: Some("managed/widget".into()),
            ..ContractSection::default()
        };
        let probe = build_deploy_plan(
            project,
            "localdev",
            "widget",
            &section,
            &DeploymentCache::default(),
        )
        .unwrap();
        let cache = DeploymentCache {
            contracts: BTreeMap::from([(
                "widget".into(),
                DeploymentEntry {
                    address: "0xfresh".into(),
                    tx_hash: "0xtx".into(),
                    runtime_ir_hash: probe.runtime_ir_hash.clone(),
                    manifest_hash: probe.manifest_hash.clone(),
                },
            )]),
            journal: BTreeMap::new(),
        };
        let plan = build_deploy_plan(project, "localdev", "widget", &section, &cache).unwrap();
        assert_eq!(plan.cache_state, PlanCacheState::UpToDate);
    }
}
