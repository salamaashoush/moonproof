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
use moonproof_contracts::providers::{
    ErasedProviders, FacadeWalletProvider, FileSystemZkConfigProvider, InProcessProofProvider,
    IndexerPublicDataProvider, NodeClientMidnightProvider, ZkConfigProvider,
};
use moonproof_contracts::types::{CircuitId, CoinPublicKey, EncPublicKey};
use moonproof_runtime::witnesses::Witnesses;
use moonproof_contracts::{deploy_contract, DeployOptions, FeeBalancingConfig};
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_session::deployments::{
    self, DeploymentEntry, JournalEntry, JournalState,
};

use ferrijs::rquickjs::{self, function::Opt, Array, Ctx, Function, Object, Promise, Value};

use crate::session::{DeployedEntry, ReplSession};
use crate::witnesses::{collect_js_witnesses, DynamicWitnesses, JsWitnesses};

use super::{install_namespace, throw};

const REGISTER_DUST_RETRIES: u32 = 5;
const REGISTER_DUST_BACKOFF: Duration = Duration::from_secs(6);

pub fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    globals.set("load", Function::new(ctx.clone(), load)?)?;
    globals.set("deploy", Function::new(ctx.clone(), deploy)?)?;
    globals.set("join", Function::new(ctx.clone(), join)?)?;
    install_contracts_namespace(ctx)
}

fn load<'js>(ctx: Ctx<'js>, path: String) -> rquickjs::Result<Object<'js>> {
    ferrijs::std::permissions::check_read(&ctx, Path::new(&path))?;
    let session = super::session(&ctx)?;
    let (id, entry) = resolve_and_load(&session, &path).map_err(|e| throw(&ctx, e))?;
    ir_handle_object(ctx, &id, &entry)
}

fn deploy<'js>(
    ctx: Ctx<'js>,
    handle: Object<'js>,
    args: Opt<Value<'js>>,
    opts: Opt<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
    let id: String = handle.get("id")?;
    let constructor_args = match args.0 {
        Some(v) => crate::host::json_bridge::js_to_runtime(&ctx, v).map_err(|e| throw(&ctx, e))?,
        None => moonproof_runtime_ir::RuntimeValue::Null,
    };
    let witnesses = build_witnesses(&ctx, opts.0.as_ref())?
        .unwrap_or_else(|| Arc::new(DynamicWitnesses(Arc::new(NoWitnesses))));
    let initial_state = read_initial_state(&ctx, opts.0.as_ref())
        .map_err(|e| throw(&ctx, e))?
        .unwrap_or(moonproof_runtime_ir::RuntimeValue::Null);
    let session = super::session(&ctx)?;
    let work = ferrijs::host::scoped(&ctx, async move {
        let (deployed_id, entry) =
            deploy_handle(&session, &id, constructor_args, witnesses, initial_state).await?;
        Ok((session, deployed_id, entry))
    });
    super::promise(&ctx, work, wrap_deployed)
}

fn join<'js>(
    ctx: Ctx<'js>,
    handle: Object<'js>,
    addr: String,
    opts: Opt<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
    let id: String = handle.get("id")?;
    let witnesses = build_witnesses(&ctx, opts.0.as_ref())?
        .unwrap_or_else(|| Arc::new(DynamicWitnesses(Arc::new(NoWitnesses))));
    let session = super::session(&ctx)?;
    let work = ferrijs::host::scoped(&ctx, async move {
        let (deployed_id, entry) = join_handle(&session, &id, &addr, witnesses).await?;
        Ok((session, deployed_id, entry))
    });
    super::promise(&ctx, work, wrap_deployed)
}

/// The deployed-contract handle, wrapped in the preamble's Proxy.
fn wrap_deployed<'js>(
    ctx: &Ctx<'js>,
    (session, deployed_id, entry): (ReplSession, String, DeployedEntry),
) -> rquickjs::Result<Value<'js>> {
    let raw = deployed_handle_object(ctx.clone(), &deployed_id, &entry, &session)?;
    let wrapper: Function<'js> = ctx.globals().get("__wrapDeployed")?;
    wrapper.call((raw,))
}

/// Pull `{initialState}` off the deploy/join options object. Returns
/// `Ok(None)` when the option is absent so callers fall back to
/// `Value::Null`.
fn read_initial_state<'js>(
    ctx: &Ctx<'js>,
    opts: Option<&Object<'js>>,
) -> Result<Option<moonproof_runtime_ir::RuntimeValue>> {
    let Some(opts) = opts else {
        return Ok(None);
    };
    let raw: Value<'js> = opts.get("initialState")?;
    if raw.is_undefined() {
        return Ok(None);
    }
    Ok(Some(crate::host::json_bridge::js_to_runtime(ctx, raw)?))
}

/// Parse the `{witnesses: {name: fn}}` option object into a
/// `DynamicWitnesses` bundle. Returns `Ok(None)` when no option was
/// passed or the bundle is empty so the caller can fall back to
/// `NoWitnesses`.
fn build_witnesses<'js>(
    ctx: &Ctx<'js>,
    opts: Option<&Object<'js>>,
) -> rquickjs::Result<Option<Arc<DynamicWitnesses>>> {
    let Some(opts) = opts else {
        return Ok(None);
    };
    let raw: Value<'js> = opts.get("witnesses")?;
    if raw.is_undefined() || raw.is_null() {
        return Ok(None);
    }
    let table = raw.into_object().ok_or_else(|| {
        throw(
            ctx,
            anyhow!("`witnesses` option must be an object of `{{name: function}}`"),
        )
    })?;
    let collected = collect_js_witnesses(ctx, Some(table))?;
    let Some(map) = collected else {
        return Ok(None);
    };
    let bundle: Arc<dyn Witnesses> = Arc::new(JsWitnesses::new(map));
    Ok(Some(Arc::new(DynamicWitnesses(bundle))))
}

fn parse_address(s: &str) -> Result<moonproof_ledger::coin_structure::contract::ContractAddress> {
    let trimmed = s.trim_start_matches("0x");
    let bytes = hex::decode(trimmed)
        .with_context(|| format!("address `{s}` is not valid hex"))?;
    let arr: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("address must be 32 bytes; got {}", bytes.len()))?;
    Ok(moonproof_ledger::coin_structure::contract::ContractAddress(
        moonproof_ledger::base_crypto::hash::HashOutput(arr),
    ))
}

async fn join_handle(
    session: &ReplSession,
    ir_id: &str,
    addr: &str,
    witnesses: Arc<DynamicWitnesses>,
) -> Result<(String, DeployedEntry)> {
    let ir_entry = session
        .ir(ir_id)
        .ok_or_else(|| anyhow!("unknown IR handle id `{ir_id}` (did it expire?)"))?;
    let address = parse_address(addr)?;
    let providers = build_providers_for_ir(session, &ir_entry.contract_dir).await?;
    let typed = load_typed_contract_ir(&ir_entry.name, &ir_entry.contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", ir_entry.name))?;

    let exec = IrExecutable::from_path(ir_path_for(&ir_entry.contract_dir), witnesses)
        .with_context(|| format!("loading IrExecutable for `{}`", ir_entry.name))?;
    let exec = attach_verifier_keys(exec, &typed, providers.as_ref()).await?;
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

fn install_contracts_namespace<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let list = {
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

    let inspect = build_inspect(ctx)?;
    let verify = Function::new(ctx.clone(), verify)?;

    install_namespace(
        ctx,
        "contracts",
        &[
            ("list", list),
            ("deployed", deployed),
            ("inspect", inspect),
            ("verify", verify),
        ],
    )
}

fn build_inspect<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
    use moonproof_runtime_ir::TypeDescriptor;

    fn descriptor_summary(d: &TypeDescriptor) -> String {
        match d {
            TypeDescriptor::Boolean => "Boolean".into(),
            TypeDescriptor::Field => "Field".into(),
            TypeDescriptor::JubjubScalar => "JubjubScalar".into(),
            TypeDescriptor::Secp256k1Base => "Secp256k1Base".into(),
            TypeDescriptor::Secp256k1Scalar => "Secp256k1Scalar".into(),
            TypeDescriptor::Secp256r1Base => "Secp256r1Base".into(),
            TypeDescriptor::Secp256r1Scalar => "Secp256r1Scalar".into(),
            TypeDescriptor::Curve25519Base => "Curve25519Base".into(),
            TypeDescriptor::Curve25519Scalar => "Curve25519Scalar".into(),
            TypeDescriptor::JubjubPoint => "JubjubPoint".into(),
            TypeDescriptor::Secp256k1Point => "Secp256k1Point".into(),
            TypeDescriptor::Secp256r1Point => "Secp256r1Point".into(),
            TypeDescriptor::Curve25519Point => "Curve25519Point".into(),
            TypeDescriptor::Uint { maxval, .. } => format!("Uint<0..{maxval}>"),
            TypeDescriptor::Bytes { length } => format!("Bytes<{length}>"),
            TypeDescriptor::Opaque { ts_type } => format!("Opaque<{ts_type}>"),
            TypeDescriptor::Tuple { types } => {
                let parts: Vec<String> = types.iter().map(descriptor_summary).collect();
                format!("Tuple<{}>", parts.join(", "))
            }
            TypeDescriptor::Vector { length, elt_type } => {
                format!("Vector<{length}, {}>", descriptor_summary(elt_type))
            }
            TypeDescriptor::Set { of } => format!("Set<{}>", descriptor_summary(of)),
            TypeDescriptor::List { of } => format!("List<{}>", descriptor_summary(of)),
            TypeDescriptor::Map { key, value } => format!(
                "Map<{}, {}>",
                descriptor_summary(key),
                descriptor_summary(value)
            ),
            TypeDescriptor::MerkleTree { depth, of } => {
                format!("MerkleTree<{depth}, {}>", descriptor_summary(of))
            }
            TypeDescriptor::HistoricMerkleTree { depth, of } => {
                format!("HistoricMerkleTree<{depth}, {}>", descriptor_summary(of))
            }
            TypeDescriptor::Counter => "Counter".into(),
            TypeDescriptor::Cell { of } => format!("Cell<{}>", descriptor_summary(of)),
            TypeDescriptor::Struct { name, .. } => format!("Struct<{name}>"),
            TypeDescriptor::Enum { name, .. } => format!("Enum<{name}>"),
            TypeDescriptor::Alias { name, .. } => format!("Alias<{name}>"),
            TypeDescriptor::Contract { name, .. } => format!("Contract<{name}>"),
            TypeDescriptor::Unknown => "Unknown".into(),
        }
    }

    Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, name: String| -> rquickjs::Result<Object<'js>> {
            let cfg = match moonproof_config::resolver::resolve() {
                Ok(c) => c,
                Err(e) => return Err(throw(&ctx, anyhow!("loading config: {e}"))),
            };
            let project_root = cfg
                .project_path
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
            let section = match cfg.merged.contracts.get(&name) {
                Some(s) => s,
                None => {
                    return Err(throw(
                        &ctx,
                        anyhow!("no [contracts.{name}] in moonproof.toml"),
                    ))
                }
            };
            let contract_dir = if let Some(d) = &section.output_dir {
                project_root.join(d)
            } else {
                moonproof_config::paths::managed_dir(&project_root, &name)
            };
            if !contract_dir.exists() {
                return Err(throw(
                    &ctx,
                    anyhow!(
                        "contract output dir {} does not exist; run `moonproof build` first",
                        contract_dir.display()
                    ),
                ));
            }
            let typed = match load_typed_contract_ir(&name, &contract_dir) {
                Ok(t) => t,
                Err(e) => return Err(throw(&ctx, anyhow!("loading typed IR: {e}"))),
            };

            let obj = Object::new(ctx.clone())?;
            obj.set("name", name.clone())?;
            obj.set("compactcVersion", typed.runtime_ir.compiler_version.clone())?;
            obj.set("languageVersion", typed.runtime_ir.language_version.clone())?;
            obj.set("runtimeVersion", typed.runtime_ir.runtime_version.clone())?;
            obj.set("schemaVersion", typed.runtime_ir.schema_version)?;
            obj.set("contractDir", contract_dir.display().to_string())?;

            let manifest = Object::new(ctx.clone())?;
            manifest.set("verifierKeys", typed.manifest.verifier_keys.len() as u32)?;
            manifest.set("proverKeys", typed.manifest.prover_keys.len() as u32)?;
            manifest.set("zkir", typed.manifest.zkir.len() as u32)?;
            obj.set("manifest", manifest)?;

            let circuits = Array::new(ctx.clone())?;
            let mut idx = 0;
            for c in typed
                .runtime_ir
                .circuits
                .iter()
                .filter(|c| c.exported && c.proof)
            {
                let entry = Object::new(ctx.clone())?;
                entry.set("name", c.name.clone())?;
                let args_arr = Array::new(ctx.clone())?;
                for (i, a) in c.arguments.iter().enumerate() {
                    args_arr
                        .set(i, format!("{}: {}", a.name, descriptor_summary(&a.arg_type)))?;
                }
                entry.set("arguments", args_arr)?;
                entry.set("result", descriptor_summary(&c.result_type))?;
                circuits.set(idx, entry)?;
                idx += 1;
            }
            obj.set("circuits", circuits)?;

            let ledger = Array::new(ctx.clone())?;
            for (i, f) in typed.runtime_ir.ledger.iter().enumerate() {
                let entry = Object::new(ctx.clone())?;
                entry.set("name", f.name.clone())?;
                entry.set("exported", f.exported)?;
                ledger.set(i, entry)?;
            }
            obj.set("ledger", ledger)?;

            let witnesses_arr = Array::new(ctx.clone())?;
            for (i, w) in typed.runtime_ir.witnesses.iter().enumerate() {
                let entry = Object::new(ctx.clone())?;
                entry.set("name", w.name.clone())?;
                let args_arr = Array::new(ctx.clone())?;
                for (j, a) in w.arguments.iter().enumerate() {
                    args_arr
                        .set(j, format!("{}: {}", a.name, descriptor_summary(&a.arg_type)))?;
                }
                entry.set("arguments", args_arr)?;
                entry.set("result", descriptor_summary(&w.result_type))?;
                witnesses_arr.set(i, entry)?;
            }
            obj.set("witnesses", witnesses_arr)?;
            Ok(obj)
        },
    )
}

#[derive(serde::Serialize)]
struct VerifyReport {
    name: String,
    network: String,
    address: String,
    matched: Vec<String>,
    mismatched: Vec<String>,
    ok: bool,
}

fn verify<'js>(
    ctx: Ctx<'js>,
    name: String,
    address_override: Opt<String>,
) -> rquickjs::Result<Promise<'js>> {
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { verify_deployment(&session, name, address_override.0).await },
        |ctx, report| super::to_js(ctx, &report),
    )
}

async fn verify_deployment(
    session: &ReplSession,
    name: String,
    address_override: Option<String>,
) -> Result<VerifyReport> {
    use moonproof_contracts::providers::{PublicDataProvider, ZkConfigProvider};
    use moonproof_contracts::types::VerifierKey;
    use moonproof_contracts::verify_contract_state;
    use moonproof_ledger::base_crypto::hash::HashOutput;
    use moonproof_ledger::coin_structure::contract::ContractAddress;

    let cfg = moonproof_config::resolver::resolve().map_err(|e| anyhow!("loading config: {e}"))?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
    let section = cfg
        .merged
        .contracts
        .get(&name)
        .ok_or_else(|| anyhow!("no [contracts.{name}] in moonproof.toml"))?;
    let contract_dir = if let Some(d) = &section.output_dir {
        project_root.join(d)
    } else {
        moonproof_config::paths::managed_dir(&project_root, &name)
    };

    let net = session.ensure_network()?;
    let address_hex = match address_override {
        Some(s) => s,
        None => {
            let cache_path = project_root
                .join(".moonproof/deployments")
                .join(format!("{}.toml", net.name));
            if !cache_path.exists() {
                bail!(
                    "no deployment cache for network `{}`; deploy first or pass an address",
                    net.name
                );
            }
            let raw = std::fs::read_to_string(&cache_path)
                .with_context(|| format!("reading {}", cache_path.display()))?;
            let parsed: serde_json::Value = toml::from_str(&raw)
                .with_context(|| format!("parsing {}", cache_path.display()))?;
            parsed
                .get("contracts")
                .and_then(|c| c.get(&name))
                .and_then(|e| e.get("address"))
                .and_then(|a| a.as_str())
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("no deployment entry for `{name}` on `{}`", net.name))?
        }
    };
    let bytes = hex::decode(address_hex.trim_start_matches("0x")).context("address hex")?;
    let arr32: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("address must be 32 bytes"))?;
    let address = ContractAddress(HashOutput(arr32));

    let typed = load_typed_contract_ir(&name, &contract_dir).context("loading typed IR")?;
    let zk_config = FileSystemZkConfigProvider::new(contract_dir.clone());
    let public_data = IndexerPublicDataProvider::new(&net.indexer_http)
        .map_err(|e| anyhow!("build IndexerPublicDataProvider: {e}"))?;

    let mut local_keys: Vec<(CircuitId, VerifierKey)> = Vec::new();
    for circuit in &typed.runtime_ir.constructor.register_operations {
        let id = CircuitId::new(circuit.clone());
        let vk = zk_config
            .get_verifier_key(&id)
            .await
            .with_context(|| format!("loading verifier key `{circuit}`"))?;
        local_keys.push((id, vk));
    }
    let on_chain = public_data
        .query_contract_state(&address, None)
        .await
        .context("query_contract_state")?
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
        name,
        network: net.name.clone(),
        address: address_hex,
        ok: mismatched.is_empty(),
        matched,
        mismatched,
    })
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
            "no `compactc` on PATH and no `moonproof toolchain` install found — \
             add the upstream compactc to PATH (its output is lifted into \
             runtime-ir.cbor) or install the runtime-ir fork via \
             `moonproof toolchain install <version>`"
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
    } else if out_dir.join("contract").join("index.js").is_file() {
        // Upstream compactc emitted stock JS but no runtime-ir.cbor (it
        // is not the runtime-ir fork) — lift its output instead.
        moonproof_compact_lift::lift_to_cbor(&out_dir, &ir_path)
            .with_context(|| format!("lifting stock compactc output in {}", out_dir.display()))?;
        ir_path
    } else {
        bail!(
            "compactc emitted neither a `runtime-ir.cbor` nor a liftable \
             `contract/index.js` under {}",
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

fn hex_address(addr: &moonproof_ledger::coin_structure::contract::ContractAddress) -> String {
    format!("0x{}", hex::encode(addr.0 .0))
}

async fn deploy_handle(
    session: &ReplSession,
    ir_id: &str,
    constructor_args: moonproof_runtime_ir::RuntimeValue,
    witnesses: Arc<DynamicWitnesses>,
    initial_private_state: moonproof_runtime_ir::RuntimeValue,
) -> Result<(String, DeployedEntry)> {
    let ir_entry = session
        .ir(ir_id)
        .ok_or_else(|| anyhow!("unknown IR handle id `{ir_id}` (did it expire?)"))?;
    let providers = build_providers_for_ir(session, &ir_entry.contract_dir).await?;
    let typed = load_typed_contract_ir(&ir_entry.name, &ir_entry.contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", ir_entry.name))?;

    let exec = IrExecutable::from_path(ir_path_for(&ir_entry.contract_dir), witnesses)
        .with_context(|| format!("loading IrExecutable for `{}`", ir_entry.name))?;
    let exec = attach_verifier_keys(exec, &typed, providers.as_ref()).await?;
    let exec = Arc::new(exec);

    let session_handle = session.ensure_wallet().await?;
    let synced = session.ensure_synced().await?;
    let dust_sk = session_handle.wallet.dust_secret_key();
    let block_ts = synced.chain_tip_ts();
    let ttl = moonproof_session::wallet::chain::ttl_from(block_ts);
    let fee_balancing =
        FeeBalancingConfig::from_synced(&synced, dust_sk, ttl);

    let opts = DeployOptions {
        constructor_args,
        initial_private_state,
        signing_key: None,
        additional_coin_enc_public_key_mappings: None,
        current_time: block_ts,
        network_id: session_handle.network.network_id.to_string(),
        persistent_state: None,
        fee_balancing: Some(fee_balancing),
        register_circuits: None,
    };

    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 0..=REGISTER_DUST_RETRIES {
        let exec_clone = exec.clone();
        let providers_clone = providers.clone();
        let opts_clone = clone_deploy_opts(&opts);
        let mut rng = session.next_rng();
        let result = deploy_contract(&mut rng, exec_clone, providers_clone, opts_clone).await;
        match result {
            Ok(deployed) => {
                let entry = DeployedEntry {
                    address: *deployed.contract_address(),
                    ir_id: ir_id.to_owned(),
                    executable: exec.clone(),
                    providers: providers.clone(),
                };
                let id = session.register_deployed(entry.clone());
                // Persist the deployment to
                // `.moonproof/deployments/<network>.toml` so CLI
                // verbs (`contract list`, `contract read`,
                // `verify`, `deploy --resume`) see this contract.
                // Best-effort: a missing project root or unwritable
                // .moonproof dir surfaces as a tracing warning, not
                // an error — REPL deploys are interactive and the
                // session-local registry is authoritative for the
                // current process.
                if let Err(e) =
                    persist_deployment_cache(session, &ir_entry, &deployed)
                {
                    tracing::warn!(target: "moonproof::console",
                        "failed to update deployment cache: {e:#}");
                }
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
                    tokio::time::sleep(REGISTER_DUST_BACKOFF).await;
                    last_err = Some(anyhow!(e));
                    continue;
                }
                return Err(anyhow!(e).context(format!("deploying `{}`", ir_entry.name)));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow!("deploy retries exhausted")))
}

/// Mirror the CLI's `moonproof deploy` cache write: same path, same
/// schema. Computes manifest digests via the shared utils helpers so
/// `moonproof verify` / `--resume` reconciliation works against
/// REPL-deployed contracts identically to CLI-deployed ones. Records
/// a `Completed` journal entry so `--resume` skips contracts the
/// REPL already deployed.
fn persist_deployment_cache(
    session: &crate::session::ReplSession,
    ir_entry: &crate::session::IrEntry,
    deployed: &moonproof_contracts::Contract<DynamicWitnesses>,
) -> Result<()> {
    let net = session.ensure_network()?;
    let cfg = moonproof_config::resolver::resolve()
        .map_err(|e| anyhow!("loading layered config: {e}"))?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
    let cache_path = deployments::deployment_cache_path(&project_root, &net.name);

    let runtime_ir_path = ir_path_for(&ir_entry.contract_dir);
    let runtime_ir_hash = moonproof_utils::sha256_file_hex(&runtime_ir_path)
        .with_context(|| format!("hashing {}", runtime_ir_path.display()))?;
    let manifest_hash = moonproof_utils::sha256_dir(&ir_entry.contract_dir.join("keys"))
        .with_context(|| format!("hashing {}/keys", ir_entry.contract_dir.display()))?;

    let address_hex = hex::encode(deployed.contract_address().0 .0);
    let tx_hash = deployed.finalized_deploy_tx().tx_hash.as_str().to_owned();

    let entry = DeploymentEntry {
        address: address_hex,
        tx_hash,
        runtime_ir_hash: runtime_ir_hash.clone(),
        manifest_hash: manifest_hash.clone(),
    };
    deployments::update_cache(&cache_path, &ir_entry.name, entry)?;

    // Mirror CLI's journal entry shape on success so a follow-up
    // `moonproof deploy --resume` recognises REPL deploys as
    // already-completed.
    let plan_hash = deployments::compute_plan_hash(
        &net.name,
        &runtime_ir_hash,
        &manifest_hash,
        &serde_json::Value::Null,
    );
    let now = chrono::Utc::now().to_rfc3339();
    deployments::write_journal(
        &cache_path,
        &ir_entry.name,
        JournalEntry {
            state: JournalState::Completed,
            plan_hash,
            started_at: now.clone(),
            finished_at: Some(now),
            retry_count: 0,
            last_step: Some("submit-deploy".to_owned()),
            last_error: None,
        },
    )?;
    Ok(())
}

fn clone_deploy_opts(o: &DeployOptions) -> DeployOptions {
    DeployOptions {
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
        register_circuits: o.register_circuits.clone(),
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
    mut exec: IrExecutable<DynamicWitnesses>,
    typed: &moonproof_codegen_core::TypedContractIR,
    providers: &ErasedProviders,
) -> Result<IrExecutable<DynamicWitnesses>> {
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

async fn build_providers_for_ir(
    session: &ReplSession,
    contract_dir: &Path,
) -> Result<Arc<ErasedProviders>> {
    use moonproof_ledger::serialize::Serializable;
    use url::Url;

    let session_handle = session.ensure_wallet().await?;
    let private_state = Arc::new(
        moonproof_contracts::providers::InMemoryPrivateStateProvider::new(),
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
