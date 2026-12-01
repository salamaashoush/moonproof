//! `moonproof contract call <name> <circuit> [args...]` — invoke a
//! provable circuit on a deployed contract.

use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_contracts::contract::Contract;
use moonproof_contracts::providers::{
    ContractModule, ContractModuleProvider, ContractModuleRegistry, ErasedProviders,
    FileSystemZkConfigProvider, ZkConfigProvider,
};
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_contracts::types::CircuitId;
use moonproof_contracts::{
    find_deployed_contract, FeeBalancingConfig, FindDeployedContractOptions,
};
use moonproof_ledger::base_crypto::hash::HashOutput;
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_runtime::{IrExecutable, NoWitnesses};
use moonproof_witness_adapters::{ConstantWitnesses, ScriptWitnesses};
use rand::RngCore;

use crate::cli::ContractCallArgs;
use crate::commands::deploy;
use crate::config::resolver::resolve;
use crate::contract_args::{
    encode_arguments, render_signature, CallSentinels, CliWitnesses, EncodeOptions, WalletKeys,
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
    let project_root = cfg.project_root()?;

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
        return print_signature(&args, &contract_dir);
    }

    let network = chain::resolve_network(args.network.as_deref())?;
    moonproof_session::wallet::confirm::confirm_irreversible_op(
        &network,
        &format!("call circuit `{}` on mainnet", args.circuit),
    )?;

    // Resolve contract address — either from --address or from cache.
    let address = resolve_call_address(&args, &project_root, &network.name)?;

    // Keystore unlock + sync.
    let ks_name = deploy::resolve_keystore_name(&cfg, args.keystore.as_deref())?;
    let (session, synced) = Box::pin(open_synced_session(&ks_name, &network)).await?;

    // Load typed IR + verifier keys.
    let typed = load_typed_contract_ir(&args.name, &contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", args.name))?;
    let circuit_def = find_call_circuit(&args, &typed)?;
    let (extra_zk_configs, contract_modules) = load_sibling_callees(
        &project_root,
        &network.name,
        &args.name,
        &cfg.merged.contracts,
    )?;
    let providers = deploy::build_providers_with_callees(
        &session,
        &contract_dir,
        &project_root,
        cfg.merged.private_state.as_ref(),
        &extra_zk_configs,
        contract_modules,
        args.wait,
    )?;

    // Pick witness backend per CLI flags.  Order: cdylib > script >
    // constant table > none.  The runtime needs a Witnesses impl
    // even for stateless contracts; NoWitnesses errors loudly if a
    // circuit unexpectedly invokes one.
    let witnesses = build_witness_backend(&args, &typed)?;

    // Build executable with attached verifier keys.
    let exec =
        load_call_executable(&args.name, &contract_dir, &typed, &providers, &witnesses).await?;

    // Find deployed contract on chain.
    let found = find_call_contract(exec, providers, address).await?;

    // Encode args matching circuit signature.
    let args_value = encode_call_args(&args, circuit_def, &project_root, &session, &synced)?;

    let dust_sk = session.wallet.dust_secret_key();
    let block_ts = synced.chain_tip_ts();
    let ttl = chain::ttl_from(block_ts);
    let fee_balancing = FeeBalancingConfig::from_synced(&synced, dust_sk, ttl);
    let initial_private_state = initial_private_state(&args)?;

    let pre_submit = build_shielded_balancer_hook(
        session.wallet.zswap_secret_keys(),
        synced.shielded.clone(),
        session.network.network_id.to_string(),
    );

    // Staged pipeline: when any `--emit-*` or `--no-submit` flag is
    // set we drive the dispatcher's staged methods directly so we can
    // intercept each stage. Without flags we keep the single-shot
    // `Contract::call` path so behaviour is unchanged for normal
    // callers.
    let target_stage = pick_stage(&args);
    if !target_stage.is_full_submit() || any_emit_set(&args) {
        let staged_options = CallOptions {
            current_time: block_ts,
            network_id: session.network.network_id.to_string(),
            fee_balancing: Some(fee_balancing),
            initial_private_state,
            ..CallOptions::default()
        };
        return run_staged(
            &args,
            &found,
            target_stage,
            args_value,
            staged_options,
            pre_submit,
            address,
        )
        .await;
    }

    let options = CallOptions {
        current_time: block_ts,
        network_id: session.network.network_id.to_string(),
        fee_balancing: Some(fee_balancing),
        initial_private_state,
        pre_submit: Some(pre_submit),
        ..CallOptions::default()
    };

    let mut rng2 = rand::thread_rng();
    let outcome = Box::pin(found.call(&mut rng2, args.circuit.as_str(), args_value, options))
        .await
        .with_context(|| format!("call `{}.{}`", args.name, args.circuit))?;

    print_call_result(
        &args,
        &outcome.finalized.tx_hash.0,
        outcome.finalized.block_height,
        address,
    );
    Ok(())
}

fn print_signature(args: &ContractCallArgs, contract_dir: &Path) -> Result<()> {
    let typed = load_typed_contract_ir(&args.name, contract_dir)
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
    if crate::output::is_json(false) {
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
    Ok(())
}

fn resolve_call_address(
    args: &ContractCallArgs,
    project_root: &Path,
    network_name: &str,
) -> Result<ContractAddress> {
    if let Some(hex) = &args.address {
        return parse_address(hex);
    }
    let cache_path = deploy::deployment_cache_path(project_root, network_name);
    let cache = deploy::read_cache(&cache_path)?;
    let entry = cache.contracts.get(&args.name).ok_or_else(|| {
        anyhow!(
            "no deployment for `{}` in {} — pass --address or run `moonproof deploy {}`",
            args.name,
            cache_path.display(),
            args.name
        )
    })?;
    parse_address(&entry.address)
}

async fn open_synced_session(
    ks_name: &str,
    network: &chain::NetworkConfig,
) -> Result<(chain::WalletSession, chain::FacadeState)> {
    let unlocked = ks_unlock::unlock_keystore(ks_name, false)?;
    let wallet = ks_unlock::with_seed_bytes(&unlocked, |seed| chain::derive_wallet(seed, network))?;
    let node = chain::connect_node(network).await?;
    let session = chain::WalletSession {
        network: network.clone(),
        wallet,
        node,
    };
    let synced = chain::sync_wallet(&session).await?;
    deploy::check_wallet_funded(&synced, &session)?;
    Ok((session, synced))
}

fn encode_call_args(
    args: &ContractCallArgs,
    circuit_def: &moonproof_runtime_ir::ir::CircuitBody,
    project_root: &Path,
    session: &chain::WalletSession,
    synced: &chain::FacadeState,
) -> Result<moonproof_runtime_ir::RuntimeValue> {
    let network_name = &session.network.name;
    let sentinels =
        build_call_sentinels(project_root, network_name, session, synced.chain_tip_ts())?;
    let mut encode_options = EncodeOptions::default();
    for (k, v) in &args.fields {
        encode_options.field_overrides.insert(k.clone(), v.clone());
    }
    apply_coin_overrides(args, session, synced, &mut encode_options)?;
    encode_arguments(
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
    })
}

fn find_call_circuit<'a>(
    args: &ContractCallArgs,
    typed: &'a moonproof_codegen_core::TypedContractIR,
) -> Result<&'a moonproof_runtime_ir::ir::CircuitBody> {
    typed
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
        })
}

async fn load_call_executable(
    name: &str,
    contract_dir: &Path,
    typed: &moonproof_codegen_core::TypedContractIR,
    providers: &ErasedProviders,
    witnesses: &Arc<CliWitnesses>,
) -> Result<Arc<IrExecutable<CliWitnesses>>> {
    let mut exec = IrExecutable::from_path(
        contract_dir.join("compiler/runtime-ir.cbor"),
        witnesses.clone(),
    )
    .or_else(|_| IrExecutable::from_path(contract_dir.join("runtime-ir.cbor"), witnesses.clone()))
    .with_context(|| format!("loading IR executable for `{name}`"))?;
    for circuit in &typed.runtime_ir.constructor.register_operations {
        let id = CircuitId::new(circuit.clone());
        let vk = providers
            .zk_config
            .get_verifier_key(&id)
            .await
            .with_context(|| format!("loading verifier key for `{circuit}`"))?;
        exec = exec.with_verifier_key(circuit.clone(), vk);
    }
    Ok(Arc::new(exec))
}

async fn find_call_contract(
    exec: Arc<IrExecutable<CliWitnesses>>,
    providers: Arc<ErasedProviders>,
    address: ContractAddress,
) -> Result<Contract<CliWitnesses>> {
    let mut rng = rand::thread_rng();
    find_deployed_contract(
        &mut rng,
        exec,
        providers,
        FindDeployedContractOptions {
            contract_address: address,
            signing_key: None,
            private_state_id: None,
            initial_private_state_bytes: None,
        },
    )
    .await
    .with_context(|| format!("find_deployed_contract({})", hex::encode(address.0 .0)))
}

/// Initial private state: prefer --private-state, otherwise `null`.
/// The runtime's call-tx path requires SOMETHING here when no
/// `private_state_id` is configured (which is our case — we don't
/// persist PS across calls from the CLI).  `Null` is the universal
/// "no prior state" value; the witness backend gets it as-is and
/// can return its own `next_private_state` from the script /
/// constant table.
fn initial_private_state(
    args: &ContractCallArgs,
) -> Result<Option<moonproof_runtime_ir::RuntimeValue>> {
    Ok(match args.private_state.as_deref() {
        Some(raw) => Some(
            serde_json::from_str::<serde_json::Value>(raw)
                .with_context(|| format!("parsing --private-state JSON `{raw}`"))?
                .into(),
        ),
        None => Some(moonproof_runtime_ir::RuntimeValue::Null),
    })
}

async fn run_staged(
    args: &ContractCallArgs,
    found: &Contract<CliWitnesses>,
    target_stage: Stage,
    args_value: moonproof_runtime_ir::RuntimeValue,
    staged_options: CallOptions,
    pre_submit: moonproof_contracts::PreSubmitTxHook,
    address: ContractAddress,
) -> Result<()> {
    let mut staged_rng = rand::thread_rng();
    let unproven = Box::pin(found.calls().build_unproven(
        &mut staged_rng,
        args.circuit.as_str(),
        args_value,
        staged_options,
    ))
    .await
    .with_context(|| format!("build unproven `{}.{}`", args.name, args.circuit))?;
    if let Some(path) = args.emit_unproven_tx.as_ref() {
        write_tagged(path, unproven.tx.unproven_tx.to_tagged_bytes()?)?;
        crate::output::esuccess(&format!(
            "emitted unproven tx {} {}",
            crate::output::badge::err_arrow(),
            crate::output::err_style::path(&path.display().to_string())
        ));
    }
    if matches!(target_stage, Stage::Build) {
        return Ok(());
    }

    // Run the same shielded-balancing pre-submit hook the
    // single-shot path uses, then prove.
    let tx_for_prove = pre_submit(unproven.tx.unproven_tx.clone())?;
    let proven = found
        .calls()
        .prove(tx_for_prove)
        .await
        .with_context(|| format!("prove `{}.{}`", args.name, args.circuit))?;
    if let Some(path) = args.emit_proven_tx.as_ref() {
        write_tagged(path, proven.to_tagged_bytes()?)?;
        crate::output::esuccess(&format!(
            "emitted proven tx {} {}",
            crate::output::badge::err_arrow(),
            crate::output::err_style::path(&path.display().to_string())
        ));
    }
    if matches!(target_stage, Stage::Prove) {
        return Ok(());
    }

    let balanced = found
        .calls()
        .balance(proven, None)
        .await
        .with_context(|| format!("balance `{}.{}`", args.name, args.circuit))?;
    if let Some(path) = args.emit_tx.as_ref() {
        write_tagged(path, balanced.to_tagged_bytes()?)?;
        crate::output::esuccess(&format!(
            "emitted balanced tx {} {}",
            crate::output::badge::err_arrow(),
            crate::output::err_style::path(&path.display().to_string())
        ));
    }
    if matches!(target_stage, Stage::Balance) {
        return Ok(());
    }

    let finalized = found
        .calls()
        .submit_and_wait(balanced)
        .await
        .with_context(|| format!("submit `{}.{}`", args.name, args.circuit))?;
    print_call_result(args, &finalized.tx_hash.0, finalized.block_height, address);
    Ok(())
}

fn print_call_result(
    args: &ContractCallArgs,
    tx_hash: &str,
    block_height: u64,
    address: ContractAddress,
) {
    if crate::output::is_json(false) {
        let _ = crate::output::print_json(&serde_json::json!({
            "name": args.name,
            "circuit": args.circuit,
            "tx_hash": tx_hash,
            "block_height": block_height,
            "address": hex::encode(address.0 .0),
        }));
    } else {
        crate::output::success(&format!(
            "{}.{} {} tx {} {}",
            crate::output::style::bold(&args.name),
            crate::output::style::cyan(&args.circuit),
            crate::output::badge::arrow(),
            crate::output::style::hash(&format!("0x{}", tx_hash.trim_start_matches("0x"))),
            crate::output::style::dim(&format!("(block {block_height})"))
        ));
    }
}

/// Pipeline stage the CLI should stop at. Derived from `--no-submit`
/// + which `--emit-*` flag is the deepest set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Build,
    Prove,
    Balance,
    Submit,
}

impl Stage {
    fn is_full_submit(self) -> bool {
        matches!(self, Self::Submit)
    }
}

fn pick_stage(args: &ContractCallArgs) -> Stage {
    if !args.no_submit {
        return Stage::Submit;
    }
    if args.emit_tx.is_some() {
        Stage::Balance
    } else if args.emit_proven_tx.is_some() {
        Stage::Prove
    } else {
        Stage::Build
    }
}

fn any_emit_set(args: &ContractCallArgs) -> bool {
    args.emit_unproven_tx.is_some() || args.emit_proven_tx.is_some() || args.emit_tx.is_some()
}

fn write_tagged(path: &Path, bytes: Vec<u8>) -> Result<()> {
    // `-` streams the raw tagged bytes to stdout so the emit can pipe
    // straight into `moonproof tx submit` (which auto-detects binary).
    if path == Path::new("-") {
        use std::io::Write;
        std::io::stdout()
            .write_all(&bytes)
            .context("write tx to stdout")?;
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create parent of {}", path.display()))?;
        }
    }
    std::fs::write(path, bytes).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

type SiblingCallees = (
    Vec<Arc<dyn ZkConfigProvider>>,
    Option<Arc<dyn ContractModuleProvider>>,
);

fn load_sibling_callees(
    project_root: &Path,
    network_name: &str,
    primary_name: &str,
    contracts: &std::collections::BTreeMap<String, crate::config::schema::ContractSection>,
) -> Result<SiblingCallees> {
    let cache_path = deploy::deployment_cache_path(project_root, network_name);
    let cache = deploy::read_cache(&cache_path)?;
    if cache.contracts.is_empty() {
        return Ok((Vec::new(), None));
    }
    let mut registry = ContractModuleRegistry::new();
    let mut extra_zks: Vec<Arc<dyn ZkConfigProvider>> = Vec::new();
    let mut bound = 0usize;
    for (sibling_name, sibling_section) in contracts {
        let Some(entry) = cache.contracts.get(sibling_name) else {
            continue;
        };
        let Ok(addr) = parse_address(&entry.address) else {
            continue;
        };
        let sibling_dir = deploy::contract_output_dir(project_root, sibling_name, sibling_section);
        let ir_path = deploy::locate_runtime_ir(&sibling_dir);
        if !ir_path.is_file() {
            continue;
        }
        let Ok(typed) = load_typed_contract_ir(sibling_name, &sibling_dir) else {
            continue;
        };
        let zk: Arc<dyn ZkConfigProvider> = Arc::new(FileSystemZkConfigProvider::new(sibling_dir));
        if sibling_name != primary_name {
            extra_zks.push(Arc::clone(&zk));
        }
        registry.insert(
            addr,
            ContractModule {
                ir: typed.runtime_ir,
                zk_config: zk,
            },
        );
        bound += 1;
    }
    if bound == 0 {
        return Ok((Vec::new(), None));
    }
    Ok((extra_zks, Some(Arc::new(registry))))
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

/// Pick the witness backend the call should use.  Order:
/// `--witnesses-script` > `--witness <k>=<v>` constant table >
/// `NoWitnesses` (errors if any witness fires).
fn build_witness_backend(
    args: &ContractCallArgs,
    typed: &moonproof_codegen_core::TypedContractIR,
) -> Result<Arc<CliWitnesses>> {
    if let Some(path) = &args.witnesses_script {
        let backend = ScriptWitnesses::spawn(path)
            .with_context(|| format!("spawning script witness backend at {}", path.display()))?;
        return Ok(Arc::new(CliWitnesses::Script(Box::new(backend))));
    }
    if !args.witnesses.is_empty() {
        let mut table = std::collections::BTreeMap::new();
        for (name, raw) in &args.witnesses {
            let descriptor = typed
                .runtime_ir
                .witnesses
                .iter()
                .find(|w| &w.name == name)
                .map(|w| &w.result_type)
                .ok_or_else(|| {
                    anyhow!(
                        "--witness `{name}` is not declared on contract `{}`; declared witnesses: {}",
                        typed.contract_name,
                        typed
                            .runtime_ir
                            .witnesses
                            .iter()
                            .map(|w| w.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                    )
                })?;
            // Coerce the value through the same encoder the circuit
            // arg path uses so `--witness round=42` goes through the
            // Uint coercion, etc.
            let encoded = crate::contract_args::encode_argument(
                descriptor,
                raw,
                &crate::contract_args::NoSentinels,
            )
            .with_context(|| format!("encoding constant for witness `{name}`"))?;
            table.insert(name.clone(), encoded);
        }
        return Ok(Arc::new(CliWitnesses::Constant(ConstantWitnesses::new(
            table,
        ))));
    }
    Ok(Arc::new(CliWitnesses::None(NoWitnesses)))
}

/// Build the wallet-side shielded balancer closure that
/// [`SubmitCallTxOptions::pre_submit`] consumes.  Mirrors the
/// canonical position of `Transacting.ts::balanceTransaction` between
/// unproven build and `prove` in midnight-wallet's call pipeline:
/// reads the imbalance the contract-emitted offer left in the tx,
/// picks coins from the synced shielded state, and merges a balancing
/// offer (with change output if needed) via `Transaction::merge`.
fn build_shielded_balancer_hook(
    zswap_keys: moonproof_ledger::zswap::keys::SecretKeys,
    shielded_state: moonproof_wallet::shielded::ShieldedState,
    network_id: String,
) -> moonproof_contracts::PreSubmitTxHook {
    Box::new(move |unproven: moonproof_contracts::tx_phase::UnprovenTx| {
        let tx = unproven.into_inner();
        let mut rng = rand::thread_rng();
        let (balanced_tx, _next_state) = moonproof_wallet::shielded::balance_contract_call_tx(
            &mut rng,
            shielded_state.clone(),
            &zswap_keys,
            tx,
            &network_id,
        )
        .map_err(|e| moonproof_contracts::ContractRuntimeError::Provider {
            provider: "pre_submit::balance_contract_call_tx",
            message: format!("wallet-side shielded balancing failed: {e}"),
        })?;
        Ok(moonproof_contracts::tx_phase::UnprovenTx::new(balanced_tx))
    })
}

/// Apply `--coin` / `--coin-color` / `--coin-token` / `--coin-value` /
/// `--recipient` flags onto `EncodeOptions::struct_overrides` so the
/// encoder can fill in `ShieldedCoinInfo` / `QualifiedShieldedCoinInfo`
/// / `ZswapCoinPublicKey` argument slots without the user passing
/// raw JSON.
fn apply_coin_overrides(
    args: &ContractCallArgs,
    session: &chain::WalletSession,
    synced: &chain::FacadeState,
    options: &mut EncodeOptions,
) -> Result<()> {
    let color_hex = parse_coin_color(args)?;

    if let Some(idx) = args.coin {
        apply_selected_coin(args, synced, idx, color_hex.as_deref(), options)?;
    } else if let (Some(value_str), Some(color)) = (args.coin_value.as_deref(), color_hex.clone()) {
        // Fresh-coin descriptor for `deposit(coin: ShieldedCoinInfo)`
        // and similar.  Generate a random nonce — the wallet that owns
        // the receiving coin needs it to be unique.
        let mut rng = rand::thread_rng();
        let mut nonce_bytes = [0u8; 32];
        rng.fill_bytes(&mut nonce_bytes);
        let parsed_value = parse_coin_value(value_str)?;
        let value = i128::try_from(parsed_value)
            .map_err(|_| anyhow!("--coin-value {parsed_value} exceeds i128 range"))?;
        let fresh = moonproof_runtime_ir::RuntimeValue::Object(std::collections::BTreeMap::from([
            (
                "nonce".to_owned(),
                moonproof_runtime_ir::RuntimeValue::String(hex::encode(nonce_bytes)),
            ),
            (
                "color".to_owned(),
                moonproof_runtime_ir::RuntimeValue::String(color),
            ),
            (
                "value".to_owned(),
                moonproof_runtime_ir::RuntimeValue::Int(value),
            ),
        ]));
        options
            .struct_overrides
            .insert("ShieldedCoinInfo".to_owned(), fresh);
    } else if args.coin_value.is_some() && color_hex.is_none() {
        bail!("--coin-value also requires --coin-color (or --coin-token)");
    } else if color_hex.is_some() && args.coin.is_none() && args.coin_value.is_none() {
        // A bare --coin-color is just a filter for --coin; on its own
        // it's a misconfiguration.
        bail!("--coin-color/--coin-token must be paired with --coin or --coin-value");
    }

    if let Some(bech32) = &args.recipient {
        let pubkey_bytes = decode_recipient_bech32(bech32, &session.network.network_id)?;
        let recipient_value =
            moonproof_runtime_ir::RuntimeValue::Object(std::collections::BTreeMap::from([(
                "bytes".to_owned(),
                moonproof_runtime_ir::RuntimeValue::String(hex::encode(pubkey_bytes)),
            )]));
        options
            .struct_overrides
            .insert("ZswapCoinPublicKey".to_owned(), recipient_value);
    }

    Ok(())
}

fn parse_coin_color(args: &ContractCallArgs) -> Result<Option<String>> {
    let color_input = args.coin_color.clone().or_else(|| args.coin_token.clone());
    Ok(match color_input.as_deref() {
        Some("NIGHT" | "night") => Some("0".repeat(64)),
        Some(other) => {
            let stripped = other.trim_start_matches("0x");
            let bytes = hex::decode(stripped)
                .with_context(|| format!("--coin-color/--coin-token `{other}` is not valid hex"))?;
            if bytes.len() != 32 {
                bail!(
                    "--coin-color must be 32 bytes (got {}); use `NIGHT` or a 64-char hex string",
                    bytes.len()
                );
            }
            Some(hex::encode(bytes))
        }
        None => None,
    })
}

fn apply_selected_coin(
    args: &ContractCallArgs,
    synced: &chain::FacadeState,
    idx: u64,
    color_hex: Option<&str>,
    options: &mut EncodeOptions,
) -> Result<()> {
    let out_of_range = || {
        anyhow!(
            "--coin {idx} out of range — wallet tracks {} live shielded coin(s); \
             run `moonproof wallet coins` to enumerate",
            synced.shielded.local().coins.size()
        )
    };
    let position = usize::try_from(idx).map_err(|_| out_of_range())?;
    let coin = synced
        .shielded
        .local()
        .coins
        .iter()
        .nth(position)
        .ok_or_else(out_of_range)?;
    let (nullifier, qcoin) = coin;
    if synced.shielded.is_pending_spend(&nullifier) && !args.include_spent {
        bail!(
            "--coin {idx} (color {} value {}) is already in a locally-pending spend; pass \
             --include-spent if this is intentional",
            hex::encode(qcoin.type_.0 .0),
            qcoin.value
        );
    }
    if let Some(want) = color_hex {
        let got = hex::encode(qcoin.type_.0 .0);
        if got != want {
            bail!("--coin {idx} has color {got}, but --coin-color filter is {want}");
        }
    }
    let coin_value = i128::try_from(qcoin.value)
        .map_err(|_| anyhow!("--coin {idx} value {} exceeds i128 range", qcoin.value))?;
    let qualified = moonproof_runtime_ir::RuntimeValue::Object(std::collections::BTreeMap::from([
        (
            "nonce".to_owned(),
            moonproof_runtime_ir::RuntimeValue::String(hex::encode(qcoin.nonce.0 .0)),
        ),
        (
            "color".to_owned(),
            moonproof_runtime_ir::RuntimeValue::String(hex::encode(qcoin.type_.0 .0)),
        ),
        (
            "value".to_owned(),
            moonproof_runtime_ir::RuntimeValue::Int(coin_value),
        ),
        (
            "mt_index".to_owned(),
            moonproof_runtime_ir::RuntimeValue::Int(i128::from(qcoin.mt_index)),
        ),
    ]));
    options
        .struct_overrides
        .insert("QualifiedShieldedCoinInfo".to_owned(), qualified);
    // Also derive a fresh `ShieldedCoinInfo` from the same coin
    // for deposit-style circuits whose arg is the contract-side
    // freshly-emitted coin descriptor.  Same color/value as the
    // wallet input the shielded balancer picks; fresh nonce so the
    // contract's coin commitment is distinct from the wallet's.
    // When the circuit's arg is QualifiedShieldedCoinInfo (e.g.
    // withdraw) the encoder ignores this slot.
    let mut fresh_nonce = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut fresh_nonce);
    let fresh = moonproof_runtime_ir::RuntimeValue::Object(std::collections::BTreeMap::from([
        (
            "nonce".to_owned(),
            moonproof_runtime_ir::RuntimeValue::String(hex::encode(fresh_nonce)),
        ),
        (
            "color".to_owned(),
            moonproof_runtime_ir::RuntimeValue::String(hex::encode(qcoin.type_.0 .0)),
        ),
        (
            "value".to_owned(),
            moonproof_runtime_ir::RuntimeValue::Int(coin_value),
        ),
    ]));
    options
        .struct_overrides
        .insert("ShieldedCoinInfo".to_owned(), fresh);
    Ok(())
}

fn parse_coin_value(s: &str) -> Result<u128> {
    let trimmed = s.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u128::from_str_radix(hex, 16)
            .with_context(|| format!("--coin-value `{s}` is not valid hex"));
    }
    let cleaned: String = trimmed.chars().filter(|c| *c != '_').collect();
    let last = cleaned.chars().last().unwrap_or(' ');
    let (digits, factor) = match last.to_ascii_lowercase() {
        'k' => (&cleaned[..cleaned.len() - 1], 1_000u128),
        'm' => (&cleaned[..cleaned.len() - 1], 1_000_000u128),
        'b' | 'g' => (&cleaned[..cleaned.len() - 1], 1_000_000_000u128),
        _ => (cleaned.as_str(), 1u128),
    };
    let n: u128 = digits
        .parse()
        .with_context(|| format!("--coin-value `{s}` is not a valid integer"))?;
    n.checked_mul(factor)
        .ok_or_else(|| anyhow!("--coin-value `{s}` overflows u128"))
}

fn decode_recipient_bech32(
    s: &str,
    network: &moonproof_wallet::abstractions::NetworkId,
) -> Result<[u8; 32]> {
    let _ = network; // shielded addresses encode the network internally
    let addr = moonproof_wallet::address::ShieldedAddress::parse(s)
        .map_err(|e| anyhow!("--recipient `{s}` is not a valid shielded bech32 address: {e}"))?;
    Ok(addr.coin_public_key.0)
}

/// Build the sentinel resolver for a `contract call` invocation —
/// pulls coin / encryption pubkeys from the unlocked primary keystore,
/// loads every cached deployment for the current network, and stamps
/// the chain-tip timestamp for `@now`.
fn build_call_sentinels(
    project_root: &Path,
    network_name: &str,
    session: &chain::WalletSession,
    block_ts: moonproof_ledger::base_crypto::time::Timestamp,
) -> Result<CallSentinels> {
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
        block_ts_secs: block_ts.to_secs(),
    })
}
