//! `moonproof deploy` — submit one or more contract deploys to the
//! configured network.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_codegen_core::{load_typed_contract_ir, TypedContractIR};
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::providers::{
    ContractProviders, FacadeWalletProvider, FileSystemZkConfigProvider,
    InMemoryPrivateStateProvider, IndexerPublicDataProvider, MoonproofProofProvider,
    NodeClientMidnightProvider,
};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::{deploy_contract, DeployContractOptions, FeeBalancingConfig, IrExecutable};
use moonproof_wallet::TokenType;
use sha2::{Digest, Sha256};
use url::Url;

use crate::cli::DeployArgs;
use crate::config::resolver::resolve;
use crate::config::schema::ContractSection;
use crate::wallet::{chain, unlock as ks_unlock};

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
    chain::assert_not_mainnet(&network)?;

    let target_sections = resolve_targets(&cfg.merged.contracts, &args.contracts)?;
    if target_sections.is_empty() {
        println!("no contracts matched — nothing to deploy");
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

    // Cache directory for deployed addresses.
    let cache_path = deployment_cache_path(&project_root, &network.name);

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
                println!("{name}: deployed at {address} (tx {tx_hash})");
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
    synced: &chain::SyncedWallet,
    cache_path: &Path,
    args: &DeployArgs,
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

    // Cache lookup.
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
            }
        }
    }

    // Build providers + executable.
    let providers = build_providers(session, &contract_dir).await?;
    let constructor_args = build_constructor_args(section)?;
    let executable = Arc::new(
        IrExecutable::from_path(&ir_path, Arc::new(moonproof_runtime::NoWitnesses))
            .with_context(|| format!("loading IrExecutable for `{name}`"))?,
    );
    let executable = attach_verifier_keys(executable, &typed, &providers).await?;

    let dust_sk = session.wallet.dust_secret_key();
    let block_ts = synced.block_ts;
    let ttl = chain::ttl_from(block_ts);
    let fee_balancing = FeeBalancingConfig::new(synced.facade.dust.clone(), dust_sk, block_ts, ttl);

    let deploy_opts = DeployContractOptions {
        constructor_args,
        initial_private_state: serde_json::Value::Null,
        signing_key: None,
        additional_coin_enc_public_key_mappings: None,
        current_time: block_ts,
        network_id: session.network.network_id.to_string(),
        persistent_state: None,
        fee_balancing: Some(fee_balancing),
    };

    // Submit with dust-accrual retry.
    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 0..=REGISTER_DUST_RETRIES {
        let mut rng = rand::rngs::StdRng::from_entropy_compat();
        match deploy_contract(
            &mut rng,
            executable.clone(),
            providers.clone(),
            DeployContractOptions {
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
            },
        )
        .await
        {
            Ok(deployed) => {
                let address = moonproof_runtime::state::contract_address_to_hex(
                    &deployed.deploy_tx_data.public.contract_address,
                );
                let tx_hash = format!("{:?}", deployed.deploy_tx_data.public.finalized.tx_hash);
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
                    tokio::time::sleep(REGISTER_DUST_BACKOFF).await;
                    last_err = Some(anyhow!(e));
                    continue;
                }
                return Err(anyhow!(e));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow!("deploy retries exhausted")))
}

/// Compose a `ContractProviders` bundle from the synced wallet
/// session.  ZkConfig points at the contract's compactc output dir
/// (where `keys/<circuit>.{prover,verifier}` live).
pub(crate) async fn build_providers(
    session: &chain::WalletSession,
    contract_dir: &Path,
) -> Result<Arc<ContractProviders>> {
    let private_state = Arc::new(InMemoryPrivateStateProvider::new());
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&session.network.indexer_http)
            .map_err(|e| anyhow!("build IndexerPublicDataProvider: {e}"))?,
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(contract_dir.to_path_buf()));
    let prover_engine =
        Arc::new(ProverEngine::from_env().context("init ProverEngine (MIDNIGHT_DATA_DIR)")?);
    let proof = Arc::new(
        MoonproofProofProvider::new(EngineProvingProvider::new(prover_engine))
            .with_zk_config(zk_config.clone()),
    );

    let zswap = session.wallet.zswap_secret_keys();
    let coin_pk = CoinPublicKey(zswap.coin_public_key().0 .0);
    let enc_pk = encode_enc_pk(&zswap)?;
    let wallet_provider = Arc::new(FacadeWalletProvider::new(coin_pk, enc_pk));

    let _node_url = Url::parse(&session.network.node_ws).context("parsing node WebSocket URL")?;
    let midnight = Arc::new(NodeClientMidnightProvider::new(session.node.clone()));

    Ok(Arc::new(ContractProviders::new(
        private_state,
        public_data,
        zk_config,
        proof,
        wallet_provider,
        midnight,
    )))
}

async fn attach_verifier_keys(
    exec: Arc<IrExecutable<moonproof_runtime::NoWitnesses>>,
    typed: &TypedContractIR,
    providers: &ContractProviders,
) -> Result<Arc<IrExecutable<moonproof_runtime::NoWitnesses>>> {
    use moonproof_runtime::providers::ZkConfigProvider;
    let mut keys = std::collections::HashMap::new();
    for circuit in &typed.runtime_ir.constructor.register_operations {
        let id = CircuitId::new(circuit.clone());
        let vk = providers
            .zk_config
            .get_verifier_key(&id)
            .await
            .with_context(|| format!("loading verifier key for `{circuit}`"))?;
        keys.insert(circuit.clone(), vk);
    }
    let exec_with_keys = Arc::try_unwrap(exec)
        .map(|e| e.with_verifier_keys(keys.clone()))
        .unwrap_or_else(|arc| {
            // Already shared — re-build by re-loading.  Cheap, IR
            // already in memory.
            (*arc).clone_with_verifier_keys(keys)
        });
    Ok(Arc::new(exec_with_keys))
}

fn encode_enc_pk(keys: &midnight_zswap::keys::SecretKeys) -> Result<EncPublicKey> {
    use midnight_serialize::Serializable;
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
    project_root.join("zk").join(name)
}

fn resolve_targets(
    all: &BTreeMap<String, ContractSection>,
    requested: &[String],
) -> Result<Vec<(String, ContractSection)>> {
    if requested.is_empty() {
        return Ok(all.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    }
    let mut out = Vec::with_capacity(requested.len());
    for n in requested {
        let s = all.get(n).ok_or_else(|| {
            anyhow!("contract `{n}` is not declared in [contracts.*] of moonproof.toml")
        })?;
        out.push((n.clone(), s.clone()));
    }
    Ok(out)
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
        .and_then(|w| w.default_keystore.clone())
        .ok_or_else(|| {
            anyhow!(
                "no --keystore given and `[wallet] default_keystore` is not set in \
                 moonproof.toml"
            )
        })
}

pub(crate) fn check_wallet_funded(
    synced: &chain::SyncedWallet,
    session: &chain::WalletSession,
) -> Result<()> {
    let native = TokenType::new("native");
    let night_avail = synced.facade.unshielded.available_balance(&native);
    if night_avail == 0 {
        bail!(
            "deployer wallet has 0 NIGHT at {} — run `moonproof faucet --keystore <name>` (localdev) \
             or fund via the testnet faucet first",
            session.wallet.bech32_address
        );
    }
    let dust_avail = moonproof_wallet::dust_wallet_balance(&synced.facade.dust, synced.block_ts);
    if dust_avail == 0 {
        bail!(
            "deployer wallet has 0 DUST — run `moonproof wallet register-dust --keystore <name>` \
             and re-try once the balance accrues",
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Constructor args (toml::Value -> serde_json::Value)
// ---------------------------------------------------------------------------

fn build_constructor_args(section: &ContractSection) -> Result<serde_json::Value> {
    if section.constructor_args.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    let mut map = serde_json::Map::with_capacity(section.constructor_args.len());
    for (k, v) in &section.constructor_args {
        map.insert(k.clone(), toml_to_json(v)?);
    }
    Ok(serde_json::Value::Object(map))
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

// ---------------------------------------------------------------------------
// .moonproof/deployments/<network>.toml cache
// ---------------------------------------------------------------------------

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct DeploymentCache {
    #[serde(default)]
    pub contracts: BTreeMap<String, DeploymentEntry>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct DeploymentEntry {
    pub address: String,
    pub tx_hash: String,
    pub runtime_ir_hash: String,
    pub manifest_hash: String,
}

/// Resolve the location of `runtime-ir.json` — accept compactc's
/// nested `compiler/runtime-ir.json` layout as well as the
/// fixture-style flat layout.
pub(crate) fn locate_runtime_ir(contract_dir: &Path) -> PathBuf {
    let nested = contract_dir.join("compiler").join("runtime-ir.json");
    if nested.exists() {
        return nested;
    }
    contract_dir.join("runtime-ir.json")
}

pub(crate) fn deployment_cache_path(project_root: &Path, network_name: &str) -> PathBuf {
    project_root
        .join(".moonproof/deployments")
        .join(format!("{network_name}.toml"))
}

pub(crate) fn read_cache(path: &Path) -> Result<DeploymentCache> {
    if !path.exists() {
        return Ok(DeploymentCache::default());
    }
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let cache: DeploymentCache =
        toml::from_str(&raw).with_context(|| format!("parsing {}", path.display()))?;
    Ok(cache)
}

fn update_cache(path: &Path, name: &str, entry: DeploymentEntry) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let mut cache = read_cache(path)?;
    cache.contracts.insert(name.to_owned(), entry);
    let body = toml::to_string_pretty(&cache).context("serializing deployment cache")?;
    std::fs::write(path, body).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Hashing helpers — identify whether the local artifacts match the
// last-deployed-from set.
// ---------------------------------------------------------------------------

fn sha256_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(hex::encode(h.finalize()))
}

fn sha256_dir(path: &Path) -> Result<String> {
    if !path.exists() {
        return Ok(String::new());
    }
    let mut h = Sha256::new();
    let mut entries: Vec<_> = std::fs::read_dir(path)
        .with_context(|| format!("reading {}", path.display()))?
        .filter_map(|e| e.ok())
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for e in entries {
        let bytes =
            std::fs::read(e.path()).with_context(|| format!("reading {}", e.path().display()))?;
        h.update(e.file_name().to_string_lossy().as_bytes());
        h.update(b":");
        h.update(&bytes);
        h.update(b"\n");
    }
    Ok(hex::encode(h.finalize()))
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
        keys: std::collections::HashMap<String, moonproof_runtime::types::VerifierKey>,
    ) -> Self;
}

impl IrExecutableExt for IrExecutable<moonproof_runtime::NoWitnesses> {
    fn clone_with_verifier_keys(
        &self,
        keys: std::collections::HashMap<String, moonproof_runtime::types::VerifierKey>,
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

    #[test]
    fn toml_to_json_handles_primitives() {
        let v = toml::Value::Integer(42);
        assert_eq!(toml_to_json(&v).unwrap(), serde_json::json!(42));
        let v = toml::Value::Boolean(true);
        assert_eq!(toml_to_json(&v).unwrap(), serde_json::json!(true));
        let v = toml::Value::String("hi".into());
        assert_eq!(toml_to_json(&v).unwrap(), serde_json::json!("hi"));
    }

    #[test]
    fn build_constructor_args_returns_null_when_empty() {
        let mut s = ContractSection::default();
        assert!(s.constructor_args.is_empty());
        assert_eq!(build_constructor_args(&s).unwrap(), serde_json::Value::Null);
    }

    #[test]
    fn build_constructor_args_emits_object_when_present() {
        let mut s = ContractSection::default();
        s.constructor_args
            .insert("admin".to_owned(), toml::Value::String("0xdead".into()));
        s.constructor_args
            .insert("limit".to_owned(), toml::Value::Integer(1000));
        let v = build_constructor_args(&s).unwrap();
        assert_eq!(v["admin"], "0xdead");
        assert_eq!(v["limit"], 1000);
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
}
