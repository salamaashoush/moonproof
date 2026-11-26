//! `load`, `deploy`, `join`, `scopedTx` and `contracts.*`: the contract
//! surface a script reaches for first.
//!
//! `load(path)` answers an `Artifact` for a compiled contract. `deploy`,
//! `join` and `scopedTx` act on the session's network through the chain
//! `connect()` answers, so they are that chain's `deploy`, `join` and
//! `batch`.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context as _, Result};
use ferrijs::rquickjs::{self, function::Opt, Array, Class, Ctx, Function, Object, Promise, Value};

use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_contracts::providers::{FileSystemZkConfigProvider, IndexerPublicDataProvider};
use moonproof_contracts::types::CircuitId;

use crate::session::Session;

use super::testing::{on_session_chain, ArtifactJs};
use super::{install_namespace, throw};

pub fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    globals.set("load", Function::new(ctx.clone(), load)?.with_name("load")?)?;
    globals.set("deploy", Function::new(ctx.clone(), deploy)?.with_name("deploy")?)?;
    globals.set("join", Function::new(ctx.clone(), join)?.with_name("join")?)?;
    globals.set("scopedTx", Function::new(ctx.clone(), scoped_tx)?.with_name("scopedTx")?)?;
    install_contracts_namespace(ctx)
}

/// `load(path)`: the compiled contract at `path`, a `.compact` source
/// (compiled on demand), its output directory, or its `runtime-ir.cbor`.
fn load(
    ctx: Ctx<'_>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
    )]
    path: String,
) -> rquickjs::Result<Class<'_, ArtifactJs>> {
    ferrijs::std::permissions::check_read(&ctx, Path::new(&path))?;
    let artifact = moonproof_testkit::Artifact::load(Path::new(&path)).map_err(|e| throw(&ctx, e.into()))?;
    Class::instance(ctx, ArtifactJs::new(artifact))
}

/// `deploy(contract, args?, options?)`: `connect().deploy(contract, { ...options, args })`.
fn deploy<'js>(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'js>,
    contract: Value<'js>,
    args: Opt<Value<'js>>,
    options: Opt<Value<'js>>,
) -> rquickjs::Result<Promise<'js>> {
    let options = with_args(&ctx, options.0, args.0)?;
    on_session_chain(&ctx, move |ctx, chain| chain.deploy(ctx.clone(), contract, Opt(Some(options))))
}

/// `join(contract, address, options?)`: `connect().join(contract, address, options)`.
fn join<'js>(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'js>,
    contract: Value<'js>,
    address: String,
    options: Opt<Value<'js>>,
) -> rquickjs::Result<Promise<'js>> {
    on_session_chain(&ctx, move |ctx, chain| chain.join(ctx.clone(), contract, address, options))
}

/// `scopedTx(body)`: `connect().batch(body)`.
fn scoped_tx<'js>(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'js>,
    body: Function<'js>,
) -> rquickjs::Result<Promise<'js>> {
    on_session_chain(&ctx, move |ctx, chain| chain.batch(ctx.clone(), body))
}

/// `{ ...options, args }`.
fn with_args<'js>(
    ctx: &Ctx<'js>,
    options: Option<Value<'js>>,
    args: Option<Value<'js>>,
) -> rquickjs::Result<Value<'js>> {
    let merged = Object::new(ctx.clone())?;
    if let Some(options) = options.filter(|v| !v.is_undefined() && !v.is_null()) {
        let options = options
            .into_object()
            .ok_or_else(|| throw(ctx, anyhow!("deploy options are an object")))?;
        for entry in options.props::<String, Value<'js>>() {
            let (key, value) = entry?;
            merged.set(key, value)?;
        }
    }
    if let Some(args) = args.filter(|v| !v.is_undefined()) {
        merged.set("args", args)?;
    }
    Ok(merged.into_value())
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
                for (idx, (name, sec)) in cfg.merged.contracts.iter().enumerate() {
                    let entry = Object::new(ctx.clone())?;
                    entry.set("name", name.clone())?;
                    if let Some(src) = &sec.source {
                        entry.set("source", src.clone())?;
                    }
                    if let Some(dir) = &sec.output_dir {
                        entry.set("outputDir", dir.clone())?;
                    }
                    arr.set(idx, entry)?;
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
            for (idx, c) in typed
                .runtime_ir
                .circuits
                .iter()
                .filter(|c| c.exported && c.proof)
                .enumerate()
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
    session: &Session,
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

    let net = session.network()?;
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

