//! `load`, `deploy`, `join`, `compactc`, `contracts.*` — the
//! contract surface every dapp script reaches for first.
//!
//! `load(path)` resolves a `runtime-ir.cbor` (or a contract output
//! directory containing one), parses it, and stashes it under an
//! opaque id in the session. The returned JS value is a metadata
//! object the preamble wraps as an `IrHandle` proxy.
//!
//! `deploy(handle, args?)` looks the IR back up, builds the same
//! provider stack the CLI's deploy path uses, attaches verifier
//! keys, and submits — with the dust-accrual retry loop carried
//! over from `commands::deploy`. The returned metadata object is
//! the seed for the `DeployedContract` JS proxy.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context as _, Result};
use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_prover::{EngineProvingProvider, ProverEngine};
use moonproof_runtime::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider, InProcessProofProvider,
    IndexerPublicDataProvider, NodeClientMidnightProvider, ZkConfigProvider,
};
use moonproof_runtime::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::{
    deploy_contract, DeployContractOptions, FeeBalancingConfig, IrExecutable, NoWitnesses,
};
use rand::SeedableRng;
use rquickjs::{Array, Ctx, Function, Object};

use crate::session::{DeployedEntry, ReplSession};

use super::{install_namespace, throw};

const REGISTER_DUST_RETRIES: u32 = 5;
const REGISTER_DUST_BACKOFF: Duration = Duration::from_secs(6);

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    install_load(ctx, session.clone())?;
    install_deploy(ctx, session.clone())?;
    install_join(ctx, session.clone())?;
    install_contracts_namespace(ctx, session)?;
    Ok(())
}

fn install_load<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let session_cap = session.clone();
    let load = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, path: String| -> rquickjs::Result<Object<'js>> {
            let (id, entry) = match resolve_and_load(&session_cap, &path) {
                Ok(o) => o,
                Err(e) => return Err(throw(&ctx, e)),
            };
            ir_handle_object(ctx, &id, &entry)
        },
    )?;
    ctx.globals().set("load", load)?;
    Ok(())
}

fn install_deploy<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let session_cap = session.clone();
    let deploy = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, handle: Object<'js>, args: rquickjs::function::Opt<rquickjs::Value<'js>>| -> rquickjs::Result<Object<'js>> {
            let id: String = handle.get("id")?;
            let constructor_json = match js_value_to_json(args.0.as_ref()) {
                Ok(v) => v,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let (deployed_id, entry) = match deploy_handle(&session_cap, &id, constructor_json) {
                Ok(e) => e,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let raw = deployed_handle_object(ctx.clone(), &deployed_id, &entry, &session_cap)?;
            let wrapper: Function<'js> = ctx.globals().get("__wrapDeployed")?;
            wrapper.call((raw,))
        },
    )?;
    ctx.globals().set("deploy", deploy)?;
    Ok(())
}

fn install_join<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let session_cap = session.clone();
    let join = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, handle: Object<'js>, addr: String| -> rquickjs::Result<Object<'js>> {
            let id: String = handle.get("id")?;
            let (deployed_id, entry) = match join_handle(&session_cap, &id, &addr) {
                Ok(e) => e,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let raw = deployed_handle_object(ctx.clone(), &deployed_id, &entry, &session_cap)?;
            let wrapper: Function<'js> = ctx.globals().get("__wrapDeployed")?;
            wrapper.call((raw,))
        },
    )?;
    ctx.globals().set("join", join)?;
    Ok(())
}

fn parse_address(s: &str) -> Result<midnight_coin_structure::contract::ContractAddress> {
    let trimmed = s.trim_start_matches("0x");
    let bytes = hex::decode(trimmed)
        .with_context(|| format!("address `{s}` is not valid hex"))?;
    let arr: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("address must be 32 bytes; got {}", bytes.len()))?;
    Ok(midnight_coin_structure::contract::ContractAddress(
        midnight_base_crypto::hash::HashOutput(arr),
    ))
}

fn join_handle(
    session: &ReplSession,
    ir_id: &str,
    addr: &str,
) -> Result<(String, DeployedEntry)> {
    let ir_entry = session
        .ir(ir_id)
        .ok_or_else(|| anyhow!("unknown IR handle id `{ir_id}` (did it expire?)"))?;
    let address = parse_address(addr)?;
    let providers = build_providers_for_ir(session, &ir_entry.contract_dir)?;
    let typed = load_typed_contract_ir(&ir_entry.name, &ir_entry.contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", ir_entry.name))?;

    let exec = IrExecutable::from_path(
        ir_path_for(&ir_entry.contract_dir),
        Arc::new(NoWitnesses),
    )
    .with_context(|| format!("loading IrExecutable for `{}`", ir_entry.name))?;
    let exec = session.runtime().block_on(attach_verifier_keys(
        exec,
        &typed,
        providers.as_ref(),
    ))?;
    let exec = Arc::new(exec);

    let entry = DeployedEntry {
        address,
        ir_id: ir_id.to_owned(),
        executable: exec,
        providers,
    };
    let id = session.register_deployed(entry.clone());
    Ok((id, entry))
}

fn install_contracts_namespace<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let list = {
        let _session = session.clone();
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>| -> rquickjs::Result<rquickjs::Array<'js>> {
                let cfg = match moonproof_config::resolver::resolve() {
                    Ok(c) => c,
                    Err(e) => return Err(throw(&ctx, anyhow!("loading layered config: {e}"))),
                };
                let arr = rquickjs::Array::new(ctx.clone())?;
                let mut idx = 0;
                for (name, sec) in &cfg.merged.contracts {
                    let entry = Object::new(ctx.clone())?;
                    entry.set("name", name.clone())?;
                    if let Some(src) = &sec.source {
                        entry.set("source", src.clone())?;
                    }
                    if let Some(dir) = &sec.output_dir {
                        entry.set("outputDir", dir.clone())?;
                    }
                    arr.set(idx, entry)?;
                    idx += 1;
                }
                Ok(arr)
            },
        )?
    };

    let deployed = {
        let _session = session.clone();
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, name: String| -> rquickjs::Result<rquickjs::Value<'js>> {
                let cfg = match moonproof_config::resolver::resolve() {
                    Ok(c) => c,
                    Err(e) => return Err(throw(&ctx, anyhow!("loading layered config: {e}"))),
                };
                let net = match moonproof_session::wallet::chain::resolve_network(None) {
                    Ok(n) => n,
                    Err(e) => return Err(throw(&ctx, e)),
                };
                let project_root = cfg
                    .project_path
                    .as_ref()
                    .and_then(|p| p.parent().map(Path::to_path_buf))
                    .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
                let cache_path = project_root
                    .join(".moonproof/deployments")
                    .join(format!("{}.toml", net.name));
                if !cache_path.exists() {
                    return Ok(rquickjs::Value::new_null(ctx.clone()));
                }
                let raw = match std::fs::read_to_string(&cache_path) {
                    Ok(s) => s,
                    Err(e) => return Err(throw(&ctx, anyhow!("reading {}: {e}", cache_path.display()))),
                };
                let parsed: serde_json::Value = match toml::from_str::<serde_json::Value>(&raw) {
                    Ok(v) => v,
                    Err(e) => return Err(throw(&ctx, anyhow!("parsing {}: {e}", cache_path.display()))),
                };
                let entry = parsed
                    .get("contracts")
                    .and_then(|c| c.get(&name))
                    .cloned();
                match entry {
                    Some(serde_json::Value::Object(map)) => {
                        let obj = Object::new(ctx.clone())?;
                        obj.set("name", name)?;
                        obj.set("network", net.name.clone())?;
                        if let Some(addr) = map.get("address").and_then(|v| v.as_str()) {
                            obj.set("address", addr.to_owned())?;
                        }
                        if let Some(tx) = map.get("tx_hash").and_then(|v| v.as_str()) {
                            obj.set("txHash", tx.to_owned())?;
                        }
                        Ok(obj.into_value())
                    }
                    _ => Ok(rquickjs::Value::new_null(ctx.clone())),
                }
            },
        )?
    };

    install_namespace(ctx, "contracts", &[("list", list), ("deployed", deployed)])?;
    Ok(())
}

/// Convert any path-shaped input the user might pass into `load()`
/// into the on-disk `(name, contract_dir, runtime-ir.cbor path)`
/// triple the loader needs. Accepts:
///
/// - A `.compact` source — invokes `compactc` (cached by source
///   SHA-256 under `<XDG_CACHE>/moonproof/compactc/<hash>/`) and
///   loads the resulting IR.
/// - A contract output dir, its `compiler/` subdir, or the
///   `runtime-ir.cbor` file directly.
fn resolve_ir_path(path: &str) -> Result<(String, PathBuf, PathBuf)> {
    let raw = PathBuf::from(path);
    if raw.is_file() && raw.extension().and_then(|s| s.to_str()) == Some("compact") {
        return compile_and_resolve(&raw);
    }
    if raw.is_file() {
        let dir = raw
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| anyhow!("no parent dir for {}", raw.display()))?;
        let parent_dir = if dir.file_name().and_then(|n| n.to_str()) == Some("compiler") {
            dir.parent().map(Path::to_path_buf).unwrap_or(dir.clone())
        } else {
            dir.clone()
        };
        let name = parent_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("contract")
            .to_owned();
        return Ok((name, parent_dir, raw));
    }
    if raw.is_dir() {
        let nested = raw.join("compiler").join("runtime-ir.cbor");
        if nested.exists() {
            let name = raw
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("contract")
                .to_owned();
            return Ok((name, raw.clone(), nested));
        }
        let flat = raw.join("runtime-ir.cbor");
        if flat.exists() {
            let name = raw
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("contract")
                .to_owned();
            return Ok((name, raw.clone(), flat));
        }
    }
    bail!(
        "no runtime-ir.cbor at `{}` (accepts a `.compact` source, a contract dir, \
         its `compiler/` subdir, or the runtime-ir.cbor file directly)",
        path
    )
}

/// Run `compactc` on a `.compact` source, caching the output dir
/// under `<XDG_CACHE>/moonproof/compactc/<sha256(source)>/`. A
/// matching cache hit reuses the prior compile; a miss invokes
/// `compactc` exactly once and writes a `.source-path` marker so
/// repeat REPL sessions can identify which input the cache entry
/// corresponds to.
fn compile_and_resolve(source_path: &Path) -> Result<(String, PathBuf, PathBuf)> {
    use sha2::{Digest, Sha256};

    let bytes = std::fs::read(source_path)
        .with_context(|| format!("reading {}", source_path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let hash = hex::encode(hasher.finalize());

    let cache_root = dirs::cache_dir()
        .ok_or_else(|| anyhow!("no cache dir available for compactc output"))?
        .join("moonproof")
        .join("compactc");
    let out_dir = cache_root.join(&hash);
    let ir_path = out_dir.join("runtime-ir.cbor");
    let nested_ir = out_dir.join("compiler").join("runtime-ir.cbor");
    let name = source_path
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("contract")
        .to_owned();

    if ir_path.exists() || nested_ir.exists() {
        let resolved = if nested_ir.exists() { nested_ir } else { ir_path };
        return Ok((name, out_dir, resolved));
    }

    let compactc = resolve_compactc().ok_or_else(|| {
        anyhow!(
            "compactc not on PATH and no `moonproof toolchain` install found — \
             run `moonproof toolchain install <version>` then `moonproof toolchain use <version>`, \
             or add a compactc binary to PATH"
        )
    })?;
    std::fs::create_dir_all(&out_dir)
        .with_context(|| format!("creating cache dir {}", out_dir.display()))?;
    let status = std::process::Command::new(&compactc)
        .arg(source_path)
        .arg(&out_dir)
        .status()
        .with_context(|| format!("invoking {}", compactc.display()))?;
    if !status.success() {
        bail!(
            "compactc exited with status {status} for `{}`",
            source_path.display()
        );
    }
    // Record what input this cache entry corresponds to so a future
    // session can answer "where did this IR come from". Best-effort.
    let _ = std::fs::write(out_dir.join(".source-path"), source_path.display().to_string());

    let resolved = if nested_ir.exists() {
        nested_ir
    } else if ir_path.exists() {
        ir_path
    } else {
        bail!(
            "compactc finished without emitting a `runtime-ir.cbor` under {}",
            out_dir.display()
        );
    };
    Ok((name, out_dir, resolved))
}

/// Locate the `compactc` binary. Mirrors the CLI's lookup: PATH
/// first, then any toolchain version installed under
/// `~/.compact/versions/<version>/<triple>/compactc`. Kept here as
/// a small standalone helper rather than a session-level dep so the
/// console crate stays free of the toolchain crate's directory
/// layout knowledge.
fn resolve_compactc() -> Option<PathBuf> {
    if let Some(p) = which_on_path("compactc") {
        return Some(p);
    }
    let versions_dir = dirs::home_dir()?.join(".compact").join("versions");
    let mut entries: Vec<_> = std::fs::read_dir(&versions_dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    entries.sort();
    entries.into_iter().rev().find_map(|version_dir| {
        std::fs::read_dir(&version_dir).ok()?.find_map(|triple| {
            let triple = triple.ok()?;
            let candidate = triple.path().join("compactc");
            candidate.is_file().then_some(candidate)
        })
    })
}

fn which_on_path(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let candidate = dir.join(bin);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn resolve_and_load(
    session: &ReplSession,
    path: &str,
) -> Result<(String, crate::session::IrEntry)> {
    let (name, contract_dir, ir_path) = resolve_ir_path(path)?;
    let ir = moonproof_runtime_ir::from_path(&ir_path)
        .with_context(|| format!("loading {}", ir_path.display()))?;
    let id = session.register_ir(name.clone(), contract_dir.clone(), Arc::new(ir));
    let entry = session
        .ir(&id)
        .ok_or_else(|| anyhow!("freshly registered IR `{name}` vanished from session"))?;
    Ok((id, entry))
}

fn ir_handle_object<'js>(
    ctx: Ctx<'js>,
    id: &str,
    entry: &crate::session::IrEntry,
) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("id", id.to_owned())?;
    obj.set("name", entry.name.clone())?;
    obj.set("contractDir", entry.contract_dir.display().to_string())?;
    obj.set("__handleKind", "ir")?;

    let circuits = Array::new(ctx.clone())?;
    let mut idx = 0;
    for c in &entry.ir.circuits {
        if c.exported && c.proof {
            circuits.set(idx, c.name.clone())?;
            idx += 1;
        }
    }
    obj.set("circuits", circuits)?;

    let ledger = Array::new(ctx.clone())?;
    for (i, f) in entry.ir.ledger.iter().enumerate() {
        if f.exported {
            ledger.set(i, f.name.clone())?;
        }
    }
    obj.set("ledger", ledger)?;

    let witnesses = Array::new(ctx.clone())?;
    for (i, w) in entry.ir.witnesses.iter().enumerate() {
        witnesses.set(i, w.name.clone())?;
    }
    obj.set("witnesses", witnesses)?;

    Ok(obj)
}

fn deployed_handle_object<'js>(
    ctx: Ctx<'js>,
    id: &str,
    entry: &DeployedEntry,
    session: &ReplSession,
) -> rquickjs::Result<Object<'js>> {
    let ir_entry = session
        .ir(&entry.ir_id)
        .ok_or_else(|| throw(&ctx, anyhow!("deploy lost reference to IR `{}`", entry.ir_id)))?;

    let obj = Object::new(ctx.clone())?;
    obj.set("id", id.to_owned())?;
    obj.set("name", ir_entry.name.clone())?;
    obj.set("address", hex_address(&entry.address))?;
    obj.set("__handleKind", "deployed")?;

    let circuits = Array::new(ctx.clone())?;
    let mut idx = 0;
    for c in &ir_entry.ir.circuits {
        if c.exported && c.proof {
            circuits.set(idx, c.name.clone())?;
            idx += 1;
        }
    }
    obj.set("circuits", circuits)?;

    let ledger = Array::new(ctx.clone())?;
    for (i, f) in ir_entry.ir.ledger.iter().enumerate() {
        if f.exported {
            ledger.set(i, f.name.clone())?;
        }
    }
    obj.set("ledger", ledger)?;

    Ok(obj)
}

fn hex_address(addr: &midnight_coin_structure::contract::ContractAddress) -> String {
    format!("0x{}", hex::encode(addr.0 .0))
}

fn js_value_to_json(value: Option<&rquickjs::Value<'_>>) -> Result<serde_json::Value> {
    let Some(v) = value else {
        return Ok(serde_json::Value::Null);
    };
    if v.is_undefined() || v.is_null() {
        return Ok(serde_json::Value::Null);
    }
    let ctx = v.ctx();
    match ctx.json_stringify(v.clone())? {
        Some(s) => {
            let raw = s.to_string()?;
            serde_json::from_str(&raw)
                .with_context(|| format!("parsing JSON-stringified arg `{raw}`"))
        }
        None => Ok(serde_json::Value::Null),
    }
}

fn deploy_handle(
    session: &ReplSession,
    ir_id: &str,
    constructor_args: serde_json::Value,
) -> Result<(String, DeployedEntry)> {
    let ir_entry = session
        .ir(ir_id)
        .ok_or_else(|| anyhow!("unknown IR handle id `{ir_id}` (did it expire?)"))?;
    let providers = build_providers_for_ir(session, &ir_entry.contract_dir)?;
    let typed = load_typed_contract_ir(&ir_entry.name, &ir_entry.contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", ir_entry.name))?;

    let exec = IrExecutable::from_path(
        ir_path_for(&ir_entry.contract_dir),
        Arc::new(NoWitnesses),
    )
    .with_context(|| format!("loading IrExecutable for `{}`", ir_entry.name))?;
    let exec = session.runtime().block_on(attach_verifier_keys(
        exec,
        &typed,
        providers.as_ref(),
    ))?;
    let exec = Arc::new(exec);

    let session_handle = session.ensure_wallet()?;
    let synced = session.ensure_synced()?;
    let dust_sk = session_handle.wallet.dust_secret_key();
    let block_ts = synced.chain_tip_ts();
    let ttl = moonproof_session::wallet::chain::ttl_from(block_ts);
    let fee_balancing =
        FeeBalancingConfig::new(synced.dust.clone(), dust_sk, block_ts, ttl);

    let opts = DeployContractOptions {
        constructor_args,
        initial_private_state: serde_json::Value::Null,
        signing_key: None,
        additional_coin_enc_public_key_mappings: None,
        current_time: block_ts,
        network_id: session_handle.network.network_id.to_string(),
        persistent_state: None,
        fee_balancing: Some(fee_balancing),
    };

    let runtime = session.runtime().clone();
    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 0..=REGISTER_DUST_RETRIES {
        let exec_clone = exec.clone();
        let providers_clone = providers.clone();
        let opts_clone = clone_deploy_opts(&opts);
        let result = runtime.block_on(async {
            let mut rng = rand::rngs::StdRng::from_entropy();
            deploy_contract(&mut rng, exec_clone, providers_clone, opts_clone).await
        });
        match result {
            Ok(deployed) => {
                let entry = DeployedEntry {
                    address: deployed.deploy_tx_data.public.contract_address,
                    ir_id: ir_id.to_owned(),
                    executable: exec.clone(),
                    providers: providers.clone(),
                };
                let id = session.register_deployed(entry.clone());
                return Ok((id, entry));
            }
            Err(e) => {
                let msg = format!("{e}");
                if attempt < REGISTER_DUST_RETRIES && msg.to_lowercase().contains("dust") {
                    tracing::warn!(
                        "  dust-accrual race on attempt {}/{REGISTER_DUST_RETRIES}; retrying in {}s",
                        attempt + 1,
                        REGISTER_DUST_BACKOFF.as_secs(),
                    );
                    std::thread::sleep(REGISTER_DUST_BACKOFF);
                    last_err = Some(anyhow!(e));
                    continue;
                }
                return Err(anyhow!(e).context(format!("deploying `{}`", ir_entry.name)));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow!("deploy retries exhausted")))
}

fn clone_deploy_opts(o: &DeployContractOptions) -> DeployContractOptions {
    DeployContractOptions {
        constructor_args: o.constructor_args.clone(),
        initial_private_state: o.initial_private_state.clone(),
        signing_key: o.signing_key.clone(),
        additional_coin_enc_public_key_mappings: o
            .additional_coin_enc_public_key_mappings
            .clone(),
        current_time: o.current_time,
        network_id: o.network_id.clone(),
        persistent_state: None,
        fee_balancing: o.fee_balancing.clone(),
    }
}

fn ir_path_for(contract_dir: &Path) -> PathBuf {
    let nested = contract_dir.join("compiler").join("runtime-ir.cbor");
    if nested.exists() {
        return nested;
    }
    contract_dir.join("runtime-ir.cbor")
}

async fn attach_verifier_keys(
    mut exec: IrExecutable<NoWitnesses>,
    typed: &moonproof_codegen_core::TypedContractIR,
    providers: &ErasedProviders,
) -> Result<IrExecutable<NoWitnesses>> {
    use std::collections::HashMap;
    let mut keys = HashMap::new();
    for circuit in &typed.runtime_ir.constructor.register_operations {
        let id = CircuitId::new(circuit.clone());
        let vk = providers
            .zk_config
            .get_verifier_key(&id)
            .await
            .with_context(|| format!("loading verifier key for `{circuit}`"))?;
        keys.insert(circuit.clone(), vk);
    }
    exec = exec.with_verifier_keys(keys);
    Ok(exec)
}

fn build_providers_for_ir(
    session: &ReplSession,
    contract_dir: &Path,
) -> Result<Arc<ErasedProviders>> {
    use midnight_serialize::Serializable;
    use url::Url;

    let session_handle = session.ensure_wallet()?;
    let private_state = Arc::new(
        moonproof_runtime::providers::InMemoryPrivateStateProvider::new(),
    );
    let public_data = Arc::new(
        IndexerPublicDataProvider::new(&session_handle.network.indexer_http)
            .map_err(|e| anyhow!("build IndexerPublicDataProvider: {e}"))?,
    );
    let zk_config = Arc::new(FileSystemZkConfigProvider::new(contract_dir.to_path_buf()));
    let prover_engine =
        Arc::new(ProverEngine::from_env().context("init ProverEngine (MIDNIGHT_DATA_DIR)")?);
    let proof = Arc::new(
        InProcessProofProvider::new(EngineProvingProvider::new(prover_engine))
            .with_zk_config(zk_config.clone()),
    );

    let zswap = session_handle.wallet.zswap_secret_keys();
    let coin_pk = CoinPublicKey(zswap.coin_public_key().0 .0);
    let mut buf = Vec::new();
    zswap
        .enc_public_key()
        .serialize(&mut buf)
        .map_err(|e| anyhow!("serializing enc public key: {e}"))?;
    let arr: [u8; 32] = buf
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("encryption public key is {} bytes, expected 32", buf.len()))?;
    let enc_pk = EncPublicKey(arr);
    let wallet_provider = Arc::new(FacadeWalletProvider::new(coin_pk, enc_pk));

    let _ = Url::parse(&session_handle.network.node_ws).context("parsing node WebSocket URL")?;
    let midnight = Arc::new(NodeClientMidnightProvider::new(session_handle.node.clone()));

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
