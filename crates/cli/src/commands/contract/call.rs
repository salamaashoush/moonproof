//! `moonproof contract call <name> <circuit> [args...]` — invoke a
//! provable circuit on a deployed contract.

use std::path::Path;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use midnight_base_crypto::hash::HashOutput;
use midnight_coin_structure::contract::ContractAddress;
use moonproof_codegen_core::load_typed_contract_ir;
use moonproof_runtime::providers::ZkConfigProvider;
use moonproof_runtime::tx_interfaces::CallOptions;
use moonproof_runtime::types::CircuitId;
use moonproof_runtime::providers::{HasMidnight, HasPublicData, HasProof, HasWallet, ProveTxConfig};
use moonproof_runtime::{
    create_unproven_call_tx, find_deployed_contract, FeeBalancingConfig,
    FindDeployedContractOptions, IrExecutable, NoWitnesses, UnprovenCallTxOptions,
};
use moonproof_witness_adapters::{ConstantWitnesses, ScriptWitnesses};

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
    let providers = deploy::build_providers(
        &session,
        &contract_dir,
        &project_root,
        cfg.merged.private_state.as_ref(),
    )
    .await?;

    // Pick witness backend per CLI flags.  Order: cdylib > script >
    // constant table > none.  The runtime needs a Witnesses impl
    // even for stateless contracts; NoWitnesses errors loudly if a
    // circuit unexpectedly invokes one.
    let witnesses = build_witness_backend(&args, &typed)?;

    // Build executable with attached verifier keys.
    let mut exec = IrExecutable::from_path(
        contract_dir.join("compiler/runtime-ir.cbor"),
        witnesses.clone(),
    )
    .or_else(|_| IrExecutable::from_path(contract_dir.join("runtime-ir.cbor"), witnesses.clone()))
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
        exec.clone(),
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
    let sentinels = build_call_sentinels(&project_root, &network.name, &session, synced.chain_tip_ts())?;
    let mut encode_options = EncodeOptions::default();
    for (k, v) in &args.fields {
        encode_options.field_overrides.insert(k.clone(), v.clone());
    }
    apply_coin_overrides(&args, &session, &synced, &mut encode_options)?;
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
    let block_ts = synced.chain_tip_ts();
    let ttl = chain::ttl_from(block_ts);
    let fee_balancing = FeeBalancingConfig::new(synced.dust.clone(), dust_sk, block_ts, ttl);
    // Initial private state: prefer --private-state, otherwise `null`.
    // The runtime's call-tx path requires SOMETHING here when no
    // `private_state_id` is configured (which is our case — we don't
    // persist PS across calls from the CLI).  `Null` is the universal
    // "no prior state" value; the witness backend gets it as-is and
    // can return its own `next_private_state` from the script /
    // constant table.
    let initial_private_state: Option<moonproof_runtime_ir::RuntimeValue> =
        match args.private_state.as_deref() {
            Some(raw) => Some(
                serde_json::from_str::<serde_json::Value>(raw)
                    .with_context(|| format!("parsing --private-state JSON `{raw}`"))?
                    .into(),
            ),
            None => Some(moonproof_runtime_ir::RuntimeValue::Null),
        };

    let pre_submit = build_shielded_balancer_hook(
        session.wallet.zswap_secret_keys(),
        synced.shielded.clone(),
        session.network.network_id.to_string(),
    );

    // Staged pipeline: when any `--emit-*` or `--no-submit` flag is
    // set we bypass `call_tx.call(...)` (which submits in one shot)
    // and run build → prove → balance → submit ourselves so we can
    // intercept each stage. Without flags we keep the existing
    // single-shot path so behaviour is unchanged for normal callers.
    let target_stage = pick_stage(&args);
    if !target_stage.is_full_submit() || any_emit_set(&args) {
        let unproven_options = UnprovenCallTxOptions {
            contract_address: address,
            circuit_id: CircuitId::new(&args.circuit),
            args: args_value,
            private_state_id: None,
            initial_private_state,
            network_id: session.network.network_id.to_string(),
            current_time: block_ts,
            fee_balancing: Some(fee_balancing),
            additional_coin_enc_public_key_mappings: None,
        };
        let mut staged_rng = rand::thread_rng();
        let unproven =
            create_unproven_call_tx(&mut staged_rng, &exec, &*providers, unproven_options)
                .await
                .with_context(|| format!("build unproven `{}.{}`", args.name, args.circuit))?;
        if let Some(path) = args.emit_unproven_tx.as_ref() {
            write_tagged(path, unproven.tx.unproven_tx.to_tagged_bytes()?)?;
            eprintln!("emitted unproven tx -> {}", path.display());
        }
        if matches!(target_stage, Stage::Build) {
            return Ok(());
        }

        // Run the same shielded-balancing pre-submit hook the
        // single-shot path uses, then prove.
        let tx_for_prove = pre_submit(unproven.tx.unproven_tx.clone())?;
        let proven = providers
            .proof()
            .prove_tx(tx_for_prove, &ProveTxConfig::default())
            .await
            .with_context(|| format!("prove `{}.{}`", args.name, args.circuit))?;
        if let Some(path) = args.emit_proven_tx.as_ref() {
            write_tagged(path, proven.to_tagged_bytes()?)?;
            eprintln!("emitted proven tx -> {}", path.display());
        }
        if matches!(target_stage, Stage::Prove) {
            return Ok(());
        }

        let balanced = providers
            .wallet()
            .balance_tx(proven, None)
            .await
            .with_context(|| format!("balance `{}.{}`", args.name, args.circuit))?;
        if let Some(path) = args.emit_tx.as_ref() {
            write_tagged(path, balanced.to_tagged_bytes()?)?;
            eprintln!("emitted balanced tx -> {}", path.display());
        }
        if matches!(target_stage, Stage::Balance) {
            return Ok(());
        }

        let tx_id = providers
            .midnight()
            .submit_tx(balanced)
            .await
            .with_context(|| format!("submit `{}.{}`", args.name, args.circuit))?;
        let finalized = providers
            .public_data()
            .watch_for_tx_data(&tx_id)
            .await
            .with_context(|| format!("await finalization of `{}.{}`", args.name, args.circuit))?;
        let tx_hash = format!("{:?}", finalized.tx_hash);
        let block_height = finalized.block_height;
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
        let _ = args.wait;
        return Ok(());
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
    args.emit_unproven_tx.is_some()
        || args.emit_proven_tx.is_some()
        || args.emit_tx.is_some()
}

fn write_tagged(path: &Path, bytes: Vec<u8>) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create parent of {}", path.display()))?;
        }
    }
    std::fs::write(path, bytes)
        .with_context(|| format!("write {}", path.display()))?;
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
        return Ok(Arc::new(CliWitnesses::Script(backend)));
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
    zswap_keys: midnight_zswap::keys::SecretKeys,
    shielded_state: moonproof_wallet::shielded::ShieldedState,
    network_id: String,
) -> moonproof_runtime::PreSubmitTxHook {
    Box::new(move |unproven: moonproof_runtime::tx_phase::UnprovenTx| {
        let tx = unproven.into_inner();
        let mut rng = rand::thread_rng();
        let (balanced_tx, _next_state) = moonproof_wallet::shielded::balance_contract_call_tx(
            &mut rng,
            shielded_state.clone(),
            &zswap_keys,
            tx,
            &network_id,
        )
        .map_err(|e| moonproof_runtime::ContractRuntimeError::Provider {
            provider: "pre_submit::balance_contract_call_tx",
            message: format!("wallet-side shielded balancing failed: {e}"),
        })?;
        Ok(moonproof_runtime::tx_phase::UnprovenTx::new(balanced_tx))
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
    let color_input = args.coin_color.clone().or_else(|| args.coin_token.clone());
    let color_hex = match color_input.as_deref() {
        Some("NIGHT") | Some("night") => Some("0".repeat(64)),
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
    };

    if let Some(idx) = args.coin {
        let coin = synced
            .shielded
            .local()
            .coins
            .iter()
            .nth(idx as usize)
            .map(|(nullifier, qcoin)| (nullifier, qcoin))
            .ok_or_else(|| {
                anyhow!(
                    "--coin {idx} out of range — wallet tracks {} live shielded coin(s); \
                     run `moonproof wallet coins` to enumerate",
                    synced.shielded.local().coins.size()
                )
            })?;
        let (nullifier, qcoin) = coin;
        if synced.shielded.is_pending_spend(&nullifier) && !args.include_spent {
            bail!(
                "--coin {idx} (color {} value {}) is already in a locally-pending spend; pass \
                 --include-spent if this is intentional",
                hex::encode(qcoin.type_.0 .0),
                qcoin.value
            );
        }
        if let Some(want) = &color_hex {
            let got = hex::encode(qcoin.type_.0 .0);
            if &got != want {
                bail!("--coin {idx} has color {got}, but --coin-color filter is {want}");
            }
        }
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
                moonproof_runtime_ir::RuntimeValue::Int(qcoin.value as i128),
            ),
            (
                "mt_index".to_owned(),
                moonproof_runtime_ir::RuntimeValue::Int(qcoin.mt_index as i128),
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
        {
            use rand::RngCore;
            rand::thread_rng().fill_bytes(&mut fresh_nonce);
        }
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
                moonproof_runtime_ir::RuntimeValue::Int(qcoin.value as i128),
            ),
        ]));
        options
            .struct_overrides
            .insert("ShieldedCoinInfo".to_owned(), fresh);
    } else if let (Some(value_str), Some(color)) = (args.coin_value.as_deref(), color_hex.clone()) {
        // Fresh-coin descriptor for `deposit(coin: ShieldedCoinInfo)`
        // and similar.  Generate a random nonce — the wallet that owns
        // the receiving coin needs it to be unique.
        let mut rng = rand::thread_rng();
        use rand::RngCore;
        let mut nonce_bytes = [0u8; 32];
        rng.fill_bytes(&mut nonce_bytes);
        let value_u128 = parse_coin_value(value_str)?;
        let value_i128 = i128::try_from(value_u128)
            .map_err(|_| anyhow!("--coin-value {value_u128} exceeds i128 range"))?;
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
                moonproof_runtime_ir::RuntimeValue::Int(value_i128),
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
        let recipient_value = moonproof_runtime_ir::RuntimeValue::Object(
            std::collections::BTreeMap::from([(
                "bytes".to_owned(),
                moonproof_runtime_ir::RuntimeValue::String(hex::encode(pubkey_bytes)),
            )]),
        );
        options
            .struct_overrides
            .insert("ZswapCoinPublicKey".to_owned(), recipient_value);
    }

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
