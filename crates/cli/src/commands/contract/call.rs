//! `moonproof contract call <name> <circuit> [args...]` — invoke a
//! provable circuit on a deployed contract.

use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, Context, Result};
use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::contract::ContractAddress;
use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_runtime::providers::ZkConfigProvider;
use moonproof_runtime::tx_interfaces::CallOptions;
use moonproof_runtime::types::CircuitId;
use moonproof_runtime::{
    find_deployed_contract, FeeBalancingConfig, FindDeployedContractOptions, IrExecutable,
};

use crate::cli::ContractCallArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::contract_args::{
    encode_arguments, render_signature, CallSentinels, EncodeOptions, WalletKeys,
};
use crate::wallet::{chain, unlock as ks_unlock};

pub fn run(args: ContractCallArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building tokio runtime")?;
    rt.block_on(run_async(args))
}

async fn run_async(args: ContractCallArgs) -> Result<()> {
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
        .cloned()
        .ok_or_else(|| anyhow!("contract `{}` not in [contracts.*]", args.name))?;
    let contract_dir = deploy::contract_output_dir(&project_root, &args.name, &section);

    // `--show-signature` is a fast no-network exit: read IR, print,
    // done.  Avoids wallet unlock + node round trips.
    if args.show_signature {
        let typed = load_typed_contract_ir(&args.name, &contract_dir)
            .with_context(|| format!("loading typed IR for `{}`", args.name))?;
        let circuit = typed
            .runtime_ir
            .circuits
            .iter()
            .find(|c| c.name == args.circuit && c.exported && c.proof)
            .ok_or_else(|| {
                anyhow!(
                    "circuit `{}` not exported / not provable on `{}`",
                    args.circuit,
                    args.name
                )
            })?;
        if args.json {
            let arg_objs: Vec<_> = circuit
                .arguments
                .iter()
                .map(|a| {
                    serde_json::json!({
                        "name": a.name,
                        "type": crate::contract_args::render_type(&a.arg_type),
                    })
                })
                .collect();
            println!(
                "{}",
                serde_json::json!({
                    "contract": args.name,
                    "circuit": args.circuit,
                    "signature": render_signature(&args.circuit, &circuit.arguments),
                    "arguments": arg_objs,
                })
            );
        } else {
            println!("{}", render_signature(&args.circuit, &circuit.arguments));
        }
        return Ok(());
    }

    let network = chain::resolve_network(args.network.as_deref())?;
    chain::assert_not_mainnet(&network)?;

    // Resolve contract address — either from --address or from cache.
    let address = match &args.address {
        Some(hex) => parse_address(hex)?,
        None => {
            let cache_path = deploy::deployment_cache_path(&project_root, &network.name);
            let cache = deploy::read_cache(&cache_path)?;
            let entry = cache.contracts.get(&args.name).ok_or_else(|| {
                anyhow!(
                    "no deployment for `{}` in {} — pass --address or run `moonproof deploy {}`",
                    args.name,
                    cache_path.display(),
                    args.name
                )
            })?;
            parse_address(&entry.address)?
        }
    };

    // Keystore unlock + sync.
    let ks_name = deploy::resolve_keystore_name(&cfg, args.keystore.as_deref())?;
    let unlocked = ks_unlock::unlock_keystore(&ks_name, false)?;
    let wallet =
        ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, &network))?;
    let node = chain::connect_node(&network).await?;
    let session = chain::WalletSession {
        network: network.clone(),
        wallet,
        node,
    };
    let synced = chain::sync_wallet(&session).await?;
    deploy::check_wallet_funded(&synced, &session)?;

    // Load typed IR + verifier keys.
    let typed = load_typed_contract_ir(&args.name, &contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", args.name))?;
    let circuit_def = typed
        .runtime_ir
        .circuits
        .iter()
        .find(|c| c.name == args.circuit && c.exported && c.proof)
        .ok_or_else(|| {
            anyhow!(
                "circuit `{}` not found among exported provable circuits of `{}` (have: {})",
                args.circuit,
                args.name,
                typed
                    .runtime_ir
                    .circuits
                    .iter()
                    .filter(|c| c.exported && c.proof)
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        })?;
    let providers = deploy::build_providers(&session, &contract_dir).await?;

    // Build executable with attached verifier keys.
    let mut exec = IrExecutable::from_path(
        contract_dir.join("compiler/runtime-ir.json"),
        Arc::new(moonproof_runtime::NoWitnesses),
    )
    .or_else(|_| {
        IrExecutable::from_path(
            contract_dir.join("runtime-ir.json"),
            Arc::new(moonproof_runtime::NoWitnesses),
        )
    })
    .with_context(|| format!("loading IR executable for `{}`", args.name))?;
    for circuit in &typed.runtime_ir.constructor.register_operations {
        let id = CircuitId::new(circuit.clone());
        let vk = providers
            .zk_config
            .get_verifier_key(&id)
            .await
            .with_context(|| format!("loading verifier key for `{circuit}`"))?;
        exec = exec.with_verifier_key(circuit.clone(), vk);
    }
    let exec = Arc::new(exec);

    // Find deployed contract on chain.
    let mut rng = rand::thread_rng();
    let found = find_deployed_contract(
        &mut rng,
        exec,
        providers.clone(),
        FindDeployedContractOptions {
            contract_address: address,
            signing_key: None,
            private_state_id: None,
            initial_private_state_bytes: None,
        },
    )
    .await
    .with_context(|| format!("find_deployed_contract({})", hex::encode(address.0 .0)))?;

    // Encode args matching circuit signature.
    let sentinels = build_call_sentinels(&project_root, &network.name, &session, synced.block_ts)?;
    let mut encode_options = EncodeOptions::default();
    for (k, v) in &args.fields {
        encode_options.field_overrides.insert(k.clone(), v.clone());
    }
    encode_options.map_entries = args.entries.clone();
    let args_value = encode_arguments(
        &circuit_def.arguments,
        &args.args,
        &sentinels,
        &encode_options,
    )
    .with_context(|| {
        format!(
            "encoding arguments for `{}` ({})",
            args.circuit,
            render_signature(&args.circuit, &circuit_def.arguments),
        )
    })?;

    let dust_sk = session.wallet.dust_secret_key();
    let block_ts = synced.block_ts;
    let ttl = chain::ttl_from(block_ts);
    let fee_balancing = FeeBalancingConfig::new(synced.facade.dust.clone(), dust_sk, block_ts, ttl);
    // Stateless contracts: pass `Value::Null` as the initial private
    // state so the runtime's public-only path doesn't bail with
    // `IncompleteCallTxPrivateStateConfig`.
    let initial_private_state = if typed.runtime_ir.witnesses.is_empty() {
        Some(serde_json::Value::Null)
    } else {
        None
    };
    let options = CallOptions {
        current_time: block_ts,
        network_id: session.network.network_id.to_string(),
        fee_balancing: Some(fee_balancing),
        initial_private_state,
        serialize_next_private_state: None,
        additional_coin_enc_public_key_mappings: None,
    };

    let mut rng2 = rand::thread_rng();
    let outcome = found
        .call_tx
        .call(
            &mut rng2,
            &CircuitId::new(&args.circuit),
            args_value,
            options,
        )
        .await
        .with_context(|| format!("call `{}.{}`", args.name, args.circuit))?;

    let tx_hash = format!("{:?}", outcome.finalized.tx_hash);
    let block_height = outcome.finalized.block_height;
    if args.json {
        println!(
            "{}",
            serde_json::json!({
                "name": args.name,
                "circuit": args.circuit,
                "tx_hash": tx_hash,
                "block_height": block_height,
                "address": hex::encode(address.0 .0),
            })
        );
    } else {
        println!(
            "{}.{}: tx {} (block {})",
            args.name, args.circuit, tx_hash, block_height
        );
    }
    let _ = args.wait; // wait stage not yet plumbed into runtime call surface
    Ok(())
}

fn parse_address(s: &str) -> Result<ContractAddress> {
    let trimmed = s.trim_start_matches("0x");
    let bytes =
        hex::decode(trimmed).with_context(|| format!("contract address is not valid hex: {s}"))?;
    let arr: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| anyhow!("contract address must be 32 bytes; got {}", bytes.len()))?;
    Ok(ContractAddress(HashOutput(arr)))
}

/// Build the sentinel resolver for a `contract call` invocation —
/// pulls coin / encryption pubkeys from the unlocked primary keystore,
/// loads every cached deployment for the current network, and stamps
/// the chain-tip timestamp for `@now`.
fn build_call_sentinels(
    project_root: &Path,
    network_name: &str,
    session: &chain::WalletSession,
    block_ts: midnight_base_crypto::time::Timestamp,
) -> Result<CallSentinels> {
    use midnight_serialize::Serializable;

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

    let cache_path = deploy::deployment_cache_path(project_root, network_name);
    let cache = deploy::read_cache(&cache_path)?;
    let mut by_net = std::collections::BTreeMap::new();
    for (name, entry) in &cache.contracts {
        let trimmed = entry.address.trim_start_matches("0x");
        let bytes = hex::decode(trimmed)
            .with_context(|| format!("decoding deployment address for `{name}`"))?;
        let arr: [u8; 32] = bytes.as_slice().try_into().map_err(|_| {
            anyhow!(
                "deployment address `{}` for `{name}` was {} bytes (expected 32)",
                entry.address,
                bytes.len()
            )
        })?;
        by_net.insert(name.clone(), arr);
    }
    let mut contracts = std::collections::BTreeMap::new();
    contracts.insert(network_name.to_owned(), by_net);

    Ok(CallSentinels {
        primary: WalletKeys { coin_pk, enc_pk },
        named_wallets: std::collections::BTreeMap::new(),
        contracts,
        current_network: network_name.to_owned(),
        block_ts_secs: block_ts.to_secs() as u64,
    })
}
