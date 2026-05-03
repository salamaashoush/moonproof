//! Circuit call + ledger read host fns.
//!
//! These two host functions are the dispatch targets the JS Proxy
//! wrapping a `DeployedContract` calls into:
//!
//! - `__callCircuit(deployedId, circuitName, argsJson)` — block on
//!   `find_deployed_contract` + `CallTx::call`, return the resulting
//!   tx hash + block height.
//! - `__readLedger(deployedId, fieldName)` — read a single ledger
//!   field via the indexer-backed contract state.
//!
//! Returned values are JS objects, never JSON strings.

use std::sync::Arc;

use anyhow::{anyhow, Context as _, Result};
use moonproof_runtime::tx_interfaces::CallOptions;
use moonproof_runtime::types::CircuitId;
use moonproof_runtime::{
    find_deployed_contract, FeeBalancingConfig, FindDeployedContractOptions,
};
use moonproof_session::contract_args::{encode_arguments, EncodeOptions, NoSentinels};
use rquickjs::{Ctx, Function, Object};

use crate::session::ReplSession;

use super::throw;

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let session_call = session.clone();
    let call = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              deployed_id: String,
              circuit_name: String,
              args_json: String|
              -> rquickjs::Result<Object<'js>> {
            let result = match invoke_circuit(&session_call, &deployed_id, &circuit_name, &args_json) {
                Ok(r) => r,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let obj = Object::new(ctx.clone())?;
            obj.set("circuit", circuit_name)?;
            obj.set("address", result.address_hex)?;
            obj.set("txHash", result.tx_hash)?;
            obj.set("blockHeight", result.block_height)?;
            Ok(obj)
        },
    )?;
    ctx.globals().set("__callCircuit", call)?;

    let session_read = session.clone();
    let read_ledger = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, deployed_id: String, field: String| -> rquickjs::Result<String> {
            let raw = match read_ledger_field(&session_read, &deployed_id, &field) {
                Ok(v) => v,
                Err(e) => return Err(throw(&ctx, e)),
            };
            Ok(raw)
        },
    )?;
    ctx.globals().set("__readLedger", read_ledger)?;
    Ok(())
}

fn read_ledger_field(session: &ReplSession, deployed_id: &str, field: &str) -> Result<String> {
    use moonproof_codegen_core::load_typed_contract_ir;
    use moonproof_runtime::codegen_support;

    let deployed = session
        .deployed(deployed_id)
        .ok_or_else(|| anyhow!("unknown deployed contract id `{deployed_id}`"))?;
    let ir_entry = session
        .ir(&deployed.ir_id)
        .ok_or_else(|| anyhow!("deployed contract refers to missing IR `{}`", deployed.ir_id))?;
    let typed = load_typed_contract_ir(&ir_entry.name, &ir_entry.contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", ir_entry.name))?;
    let (field_index, storage_json) = typed
        .runtime_ir
        .ledger
        .iter()
        .enumerate()
        .find_map(|(i, f)| (f.name == field).then(|| (i, f.storage.clone())))
        .ok_or_else(|| {
            anyhow!(
                "ledger field `{field}` not found on contract `{}` (have: {})",
                ir_entry.name,
                typed
                    .runtime_ir
                    .ledger
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        })?;
    let storage_kind = match &storage_json {
        serde_json::Value::Object(o) => o
            .get("storage")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .unwrap_or_default(),
        serde_json::Value::String(s) => s.clone(),
        _ => String::new(),
    };

    let providers = deployed.providers.clone();
    let address = deployed.address;

    let value: serde_json::Value = session.runtime().block_on(async move {
        let result: Result<serde_json::Value> = match storage_kind.as_str() {
            "Counter" => {
                let n = codegen_support::read_counter_field(&providers, &address, field_index)
                    .await
                    .map_err(|e| anyhow!("read Counter `{field}`: {e}"))?;
                Ok(serde_json::json!(n))
            }
            "Cell" => {
                let descriptor = parse_descriptor(&storage_json, "type")?;
                codegen_support::read_cell_field(&providers, &address, field_index, &descriptor)
                    .await
                    .map_err(|e| anyhow!("read Cell `{field}`: {e}"))
            }
            "Map" => {
                let key = parse_descriptor(&storage_json, "key")?;
                let val = parse_descriptor(&storage_json, "value")?;
                codegen_support::read_map_field(
                    &providers,
                    &address,
                    field_index,
                    &key,
                    &val,
                )
                .await
                .map_err(|e| anyhow!("read Map `{field}`: {e}"))
            }
            "Set" => {
                let descriptor = parse_descriptor(&storage_json, "type")?;
                codegen_support::read_set_field(&providers, &address, field_index, &descriptor)
                    .await
                    .map_err(|e| anyhow!("read Set `{field}`: {e}"))
            }
            "List" => {
                let descriptor = parse_descriptor(&storage_json, "type")?;
                codegen_support::read_list_field(&providers, &address, field_index, &descriptor)
                    .await
                    .map_err(|e| anyhow!("read List `{field}`: {e}"))
            }
            "MerkleTree" => codegen_support::read_merkle_tree_field(
                &providers,
                &address,
                field_index,
            )
            .await
            .map_err(|e| anyhow!("read MerkleTree `{field}`: {e}")),
            "HistoricMerkleTree" => codegen_support::read_historic_merkle_tree_field(
                &providers,
                &address,
                field_index,
            )
            .await
            .map_err(|e| anyhow!("read HistoricMerkleTree `{field}`: {e}")),
            other => Err(anyhow!(
                "ledger storage `{other}` is not recognised (expected Counter / Cell / \
                 Map / Set / List / MerkleTree / HistoricMerkleTree)"
            )),
        };
        result
    })?;
    Ok(value.to_string())
}

fn parse_descriptor(
    storage: &serde_json::Value,
    field: &str,
) -> Result<moonproof_runtime_ir::ir::TypeDescriptor> {
    let raw = storage.get(field).ok_or_else(|| {
        anyhow!(
            "ledger storage shape missing `{field}` descriptor: {}",
            storage
        )
    })?;
    serde_json::from_value(raw.clone())
        .with_context(|| format!("parsing `{field}` descriptor from ledger storage shape"))
}

struct CircuitOutcome {
    address_hex: String,
    tx_hash: String,
    block_height: u64,
}

fn invoke_circuit(
    session: &ReplSession,
    deployed_id: &str,
    circuit_name: &str,
    args_json: &str,
) -> Result<CircuitOutcome> {
    let deployed = session
        .deployed(deployed_id)
        .ok_or_else(|| anyhow!("unknown deployed contract id `{deployed_id}`"))?;
    let ir_entry = session
        .ir(&deployed.ir_id)
        .ok_or_else(|| anyhow!("deployed contract refers to missing IR `{}`", deployed.ir_id))?;
    let circuit_def = ir_entry
        .ir
        .circuits
        .iter()
        .find(|c| c.name == circuit_name && c.exported && c.proof)
        .ok_or_else(|| {
            anyhow!(
                "circuit `{circuit_name}` not exported / not provable on `{}` (have: {})",
                ir_entry.name,
                ir_entry
                    .ir
                    .circuits
                    .iter()
                    .filter(|c| c.exported && c.proof)
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;

    let parsed: Vec<serde_json::Value> = if args_json.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(args_json).context("parsing circuit args JSON")?
    };
    let args_strs: Vec<String> = parsed
        .iter()
        .map(|v| match v {
            serde_json::Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .collect();

    let encoded_args = encode_arguments(
        &circuit_def.arguments,
        &args_strs,
        &NoSentinels,
        &EncodeOptions::default(),
    )
    .with_context(|| format!("encoding args for `{circuit_name}`"))?;

    let session_handle = session.ensure_wallet()?;
    let synced = session.refresh_sync()?;
    let providers = deployed.providers.clone();
    let exec = deployed.executable.clone();
    let address = deployed.address;

    let dust_sk = session_handle.wallet.dust_secret_key();
    let block_ts = synced.chain_tip_ts();
    let ttl = moonproof_session::wallet::chain::ttl_from(block_ts);
    let fee_balancing = FeeBalancingConfig::new(synced.dust.clone(), dust_sk, block_ts, ttl);

    let outcome = session.runtime().block_on(async move {
        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::from_entropy();
        let found = find_deployed_contract(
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
        .with_context(|| {
            format!(
                "find_deployed_contract({})",
                hex::encode(address.0 .0)
            )
        })?;

        let options = CallOptions {
            current_time: block_ts,
            network_id: session_handle.network.network_id.to_string(),
            fee_balancing: Some(fee_balancing),
            initial_private_state: Some(serde_json::Value::Null),
            ..CallOptions::default()
        };
        let mut rng2 = rand::rngs::StdRng::from_entropy();
        found
            .call_tx
            .call(&mut rng2, &CircuitId::new(circuit_name), encoded_args, options)
            .await
            .with_context(|| format!("call `{circuit_name}`"))
    })?;

    let _ = Arc::strong_count(&deployed.executable); // silence unused
    let tx_hash = outcome.finalized.tx_hash.as_str().to_owned();
    let block_height = outcome.finalized.block_height;
    Ok(CircuitOutcome {
        address_hex: format!("0x{}", hex::encode(address.0 .0)),
        tx_hash,
        block_height,
    })
}

