//! `moonproof contract inspect <name>` — print the everything-known
//! summary for a project contract.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_runtime_ir::TypeDescriptor;

use crate::cli::ContractInspectArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::config::schema::ContractSection;
use crate::wallet::chain;

pub fn run(args: ContractInspectArgs) -> Result<()> {
    let cfg = resolve()?;
    let project_root = cfg
        .project_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().expect("current dir"));

    let section = cfg
        .merged
        .contracts
        .get(&args.name)
        .ok_or_else(|| anyhow!("no [contracts.{}] in moonproof.toml", args.name))?;

    let contract_dir = contract_output_dir(&project_root, &args.name, section);
    if !contract_dir.exists() {
        bail!(
            "contract output dir not found at {} — run `moonproof build` first",
            contract_dir.display()
        );
    }
    let typed = load_typed_contract_ir(&args.name, &contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", args.name))?;

    let network = chain::resolve_network(args.network.as_deref())?;
    let cache_path = deploy::deployment_cache_path(&project_root, &network.name);
    let cache = deploy::read_cache(&cache_path)?;
    let cached = cache.contracts.get(&args.name);

    let circuits: Vec<serde_json::Value> = typed
        .runtime_ir
        .circuits
        .iter()
        .filter(|c| c.exported && c.proof)
        .map(|c| {
            let args_summary: Vec<String> = c
                .arguments
                .iter()
                .map(|a| format!("{}: {}", a.name, descriptor_summary(&a.arg_type)))
                .collect();
            serde_json::json!({
                "name": c.name,
                "arguments": args_summary,
                "result": descriptor_summary(&c.result_type),
            })
        })
        .collect();

    let ledger: Vec<serde_json::Value> = typed
        .runtime_ir
        .ledger
        .iter()
        .map(|f| {
            serde_json::json!({
                "name": f.name,
                "exported": f.exported,
                "storage": f.storage,
            })
        })
        .collect();

    let witnesses: Vec<serde_json::Value> = typed
        .runtime_ir
        .witnesses
        .iter()
        .map(|w| {
            let args_summary: Vec<String> = w
                .arguments
                .iter()
                .map(|a| format!("{}: {}", a.name, descriptor_summary(&a.arg_type)))
                .collect();
            serde_json::json!({
                "name": w.name,
                "arguments": args_summary,
                "result": descriptor_summary(&w.result_type),
            })
        })
        .collect();

    let manifest_summary = serde_json::json!({
        "verifier_keys": typed.manifest.verifier_keys.len(),
        "prover_keys": typed.manifest.prover_keys.len(),
        "zkir": typed.manifest.zkir.len(),
    });

    let report = serde_json::json!({
        "name": args.name,
        "compactc_version": typed.runtime_ir.compiler_version,
        "language_version": typed.runtime_ir.language_version,
        "runtime_version": typed.runtime_ir.runtime_version,
        "schema_version": typed.runtime_ir.schema_version,
        "contract_dir": contract_dir.display().to_string(),
        "manifest": manifest_summary,
        "circuits": circuits,
        "ledger": ledger,
        "witnesses": witnesses,
        "deployed": cached.map(|e| serde_json::json!({
            "network": network.name,
            "address": e.address,
            "tx_hash": e.tx_hash,
            "runtime_ir_hash": e.runtime_ir_hash,
            "manifest_hash": e.manifest_hash,
        })),
    });

    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    let cl = circuits.len();
    let ll = ledger.len();
    let wl = witnesses.len();
    println!("{}", args.name);
    println!(
        "  compactc {} (lang {}, runtime {}, schema v{})",
        typed.runtime_ir.compiler_version,
        typed.runtime_ir.language_version,
        typed.runtime_ir.runtime_version,
        typed.runtime_ir.schema_version
    );
    println!("  output: {}", contract_dir.display());
    println!(
        "  manifest: {} verifier key(s), {} prover key(s), {} zkir(s)",
        typed.manifest.verifier_keys.len(),
        typed.manifest.prover_keys.len(),
        typed.manifest.zkir.len()
    );
    println!("  circuits ({cl}):");
    for c in typed
        .runtime_ir
        .circuits
        .iter()
        .filter(|c| c.exported && c.proof)
    {
        let args_summary: Vec<String> = c
            .arguments
            .iter()
            .map(|a| format!("{}: {}", a.name, descriptor_summary(&a.arg_type)))
            .collect();
        println!(
            "    {}({}) -> {}",
            c.name,
            args_summary.join(", "),
            descriptor_summary(&c.result_type)
        );
    }
    println!("  ledger fields ({ll}):");
    for f in &typed.runtime_ir.ledger {
        let exported = if f.exported { "exported" } else { "private" };
        println!("    {} ({exported})", f.name);
    }
    println!("  witnesses ({wl}):");
    for w in &typed.runtime_ir.witnesses {
        let args_summary: Vec<String> = w
            .arguments
            .iter()
            .map(|a| format!("{}: {}", a.name, descriptor_summary(&a.arg_type)))
            .collect();
        println!(
            "    {}({}) -> {}",
            w.name,
            args_summary.join(", "),
            descriptor_summary(&w.result_type)
        );
    }
    match cached {
        Some(e) => println!(
            "  deployed at {} on `{}` (tx {})",
            e.address, network.name, e.tx_hash
        ),
        None => println!("  deployed: <not on `{}`>", network.name),
    }
    Ok(())
}

fn contract_output_dir(project_root: &Path, name: &str, section: &ContractSection) -> PathBuf {
    if let Some(d) = &section.output_dir {
        return project_root.join(d);
    }
    moonproof_config::paths::managed_dir(project_root, name)
}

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
        TypeDescriptor::Uint { maxval, .. } => format!("Uint<0..{}>", maxval),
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
