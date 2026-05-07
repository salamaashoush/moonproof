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
use moonproof_host::tx_interfaces::CallOptions;
use moonproof_host::types::CircuitId;
use moonproof_host::{find_deployed_contract, FindDeployedContractOptions};
use moonproof_session::contract_args::{encode_arguments, EncodeOptions, NoSentinels};
use rquickjs::{Ctx, Function, Object};

use crate::session::ReplSession;
use crate::witnesses::ctx_tls;

use super::scoped::with_current_scope;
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
            let _guard = ctx_tls::install(&ctx);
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
    use moonproof_host::ledger_readers;
    use moonproof_runtime::ledger;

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
                let buf = ledger_readers::read_counter_atoms(&providers, &address, field_index)
                    .await
                    .map_err(|e| anyhow!("read Counter `{field}`: {e}"))?;
                ledger::project_atoms_as_json(&buf, &counter_descriptor())
                    .map_err(|e| anyhow!("project Counter `{field}`: {e}"))
            }
            "Cell" => {
                let descriptor = parse_descriptor(&storage_json, "type")?;
                let buf = ledger_readers::read_cell_atoms(&providers, &address, field_index)
                    .await
                    .map_err(|e| anyhow!("read Cell `{field}`: {e}"))?;
                ledger::project_atoms_as_json(&buf, &descriptor)
                    .map_err(|e| anyhow!("project Cell `{field}`: {e}"))
            }
            "Map" => {
                let key = parse_descriptor(&storage_json, "key")?;
                let val = parse_descriptor(&storage_json, "value")?;
                let entries = ledger_readers::read_map_atoms(&providers, &address, field_index)
                    .await
                    .map_err(|e| anyhow!("read Map `{field}`: {e}"))?;
                let mut obj = serde_json::Map::with_capacity(entries.len());
                for (k_buf, v_buf) in &entries {
                    let k_json = ledger::project_atoms_as_json(k_buf, &key)
                        .map_err(|e| anyhow!("project Map key `{field}`: {e}"))?;
                    let v_json = if v_buf.atoms.is_empty() {
                        serde_json::Value::Null
                    } else {
                        ledger::project_atoms_as_json(v_buf, &val)
                            .map_err(|e| anyhow!("project Map value `{field}`: {e}"))?
                    };
                    let key_str = match k_json {
                        serde_json::Value::String(s) => s,
                        other => other.to_string(),
                    };
                    obj.insert(key_str, v_json);
                }
                Ok(serde_json::Value::Object(obj))
            }
            "Set" => {
                let descriptor = parse_descriptor(&storage_json, "type")?;
                let entries = ledger_readers::read_set_atoms(&providers, &address, field_index)
                    .await
                    .map_err(|e| anyhow!("read Set `{field}`: {e}"))?;
                let mut arr = Vec::with_capacity(entries.len());
                for buf in &entries {
                    arr.push(
                        ledger::project_atoms_as_json(buf, &descriptor)
                            .map_err(|e| anyhow!("project Set entry `{field}`: {e}"))?,
                    );
                }
                Ok(serde_json::Value::Array(arr))
            }
            "List" => {
                let descriptor = parse_descriptor(&storage_json, "type")?;
                let entries = ledger_readers::read_list_atoms(&providers, &address, field_index)
                    .await
                    .map_err(|e| anyhow!("read List `{field}`: {e}"))?;
                let mut arr = Vec::with_capacity(entries.len());
                for buf in &entries {
                    if buf.atoms.is_empty() {
                        arr.push(serde_json::Value::Null);
                    } else {
                        arr.push(
                            ledger::project_atoms_as_json(buf, &descriptor)
                                .map_err(|e| anyhow!("project List entry `{field}`: {e}"))?,
                        );
                    }
                }
                Ok(serde_json::Value::Array(arr))
            }
            "MerkleTree" => {
                let snap =
                    ledger_readers::read_merkle_tree_atoms(&providers, &address, field_index)
                        .await
                        .map_err(|e| anyhow!("read MerkleTree `{field}`: {e}"))?;
                Ok(serde_json::json!({
                    "root": hex::encode(&snap.root),
                    "height": snap.height,
                }))
            }
            "HistoricMerkleTree" => {
                let snap = ledger_readers::read_historic_merkle_tree_atoms(
                    &providers,
                    &address,
                    field_index,
                )
                .await
                .map_err(|e| anyhow!("read HistoricMerkleTree `{field}`: {e}"))?;
                Ok(serde_json::json!({
                    "live": {
                        "root": hex::encode(&snap.live.root),
                        "height": snap.live.height,
                    },
                    "history": snap.history.iter().map(|s| serde_json::json!({
                        "root": hex::encode(&s.root),
                        "height": s.height,
                    })).collect::<Vec<_>>(),
                }))
            }
            other => Err(anyhow!(
                "ledger storage `{other}` is not recognised (expected Counter / Cell / \
                 Map / Set / List / MerkleTree / HistoricMerkleTree)"
            )),
        };
        result
    })?;
    Ok(value.to_string())
}

fn counter_descriptor() -> moonproof_runtime_ir::ir::TypeDescriptor {
    moonproof_runtime_ir::ir::TypeDescriptor::Uint {
        maxval: moonproof_runtime_ir::ir::IntLit::from_u128(u128::from(u64::MAX)),
        alignment_bytes: None,
    }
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
    let encoded_args: moonproof_runtime_ir::RuntimeValue = encoded_args;

    let providers = deployed.providers.clone();
    let exec = deployed.executable.clone();
    let address = deployed.address;
    let submit_ctx = session.submit_context()?;

    let mut rng = session.next_rng();
    let mut rng2 = session.next_rng();
    // If a `scopedTx` is active on this thread, route this circuit
    // call through `call_with_optional_scope` so the unproven tx
    // merges into the scope's queue instead of submitting directly.
    let scope_ctx = with_current_scope(|s| s.cloned());
    let outcome = session.runtime().block_on(async move {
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
            current_time: submit_ctx.current_time,
            network_id: submit_ctx.network_id,
            fee_balancing: Some(submit_ctx.fee_balancing),
            initial_private_state: Some(moonproof_runtime_ir::RuntimeValue::Null),
            ..CallOptions::default()
        };
        let circuit_id = CircuitId::new(circuit_name.to_owned());
        if let Some(scope) = scope_ctx.as_ref() {
            // Scope-aware path: merges into queue, no immediate
            // submit. Returns a CallTxOutcome with `finalized=None`
            // until the scope exits.
            let outcome = found
                .calls()
                .call_with_optional_scope(
                    &mut rng2,
                    &circuit_id,
                    encoded_args,
                    options,
                    Some(scope),
                )
                .await
                .with_context(|| format!("scoped call `{circuit_name}`"))?;
            // Return a dummy FinalizedCallTxData so the calling host
            // fn signature stays uniform — the real submission +
            // tx-hash come from the scope's submit() at scope exit.
            // Surface tx hash from outcome.unproven if available.
            Ok::<_, anyhow::Error>(outcome)
        } else {
            // Non-scoped path: submit + wait, return finalized data.
            let outcome = found
                .calls()
                .call_with_optional_scope(
                    &mut rng2,
                    &circuit_id,
                    encoded_args,
                    options,
                    None,
                )
                .await
                .with_context(|| format!("call `{circuit_name}`"))?;
            Ok(outcome)
        }
    })?;

    let _ = Arc::strong_count(&deployed.executable); // silence unused
    // Inside a scope, `outcome.finalized` is `None` until the scope
    // exit submits the merged batch. Surface placeholder values so
    // the JS surface stays uniform; the real tx hash returns from
    // `scopedTx`'s own resolved object.
    let (tx_hash, block_height) = match &outcome.finalized {
        Some(f) => (
            f.finalized.tx_hash.as_str().to_owned(),
            f.finalized.block_height,
        ),
        None => (String::new(), 0u64),
    };
    Ok(CircuitOutcome {
        address_hex: format!("0x{}", hex::encode(address.0 .0)),
        tx_hash,
        block_height,
    })
}

