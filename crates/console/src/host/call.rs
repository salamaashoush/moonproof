//! Circuit call + ledger read host fns.
//!
//! These two host functions are the dispatch targets the JS Proxy
//! wrapping a `DeployedContract` calls into:
//!
//! - `__callCircuit(deployedId, circuitName, args)` — resolves once
//!   `find_deployed_contract` + `CallTx::call` finish, with the
//!   circuit's return value, the tx hash and the block height.
//! - `__readLedger(deployedId, fieldName)` — resolves to a single
//!   ledger field read from the indexer-backed contract state.
//! - `__privateState(deployedId)` — what the contract's witnesses last
//!   left.
//!
//! Arguments arrive as JS values and results leave shaped by their
//! declared types, as on the in-process chain.

use anyhow::{anyhow, Context as _, Result};
use ferrijs::rquickjs::function::Opt;
use ferrijs::rquickjs::{self, Ctx, Function, Promise};
use moonproof_contracts::tx_interfaces::CallOptions;
use moonproof_contracts::types::CircuitId;
use moonproof_contracts::{find_deployed_contract, FindDeployedContractOptions};
use moonproof_runtime_ir::ir::{Storage, TypeDescriptor};
use moonproof_runtime_ir::RuntimeValue;

use crate::session::ReplSession;

use super::json_bridge::{js_to_runtime, ledger_to_js, runtime_to_js, typed_to_js};
use super::scoped::{current_scope, ConsoleScopedCtx};

pub fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    ctx.globals()
        .set("__callCircuit", Function::new(ctx.clone(), call_circuit)?)?;
    ctx.globals()
        .set("__readLedger", Function::new(ctx.clone(), read_ledger)?)?;
    ctx.globals().set(
        "__privateState",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, deployed_id: String| -> rquickjs::Result<rquickjs::Value<'js>> {
            let session = super::session(&ctx)?;
            let deployed = session
                .deployed(&deployed_id)
                .ok_or_else(|| super::throw(&ctx, anyhow!("unknown deployed contract id `{deployed_id}`")))?;
            let state = deployed
                .private_state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            runtime_to_js(&ctx, &state)
        })?,
    )
}

fn call_circuit<'js>(
    ctx: Ctx<'js>,
    deployed_id: String,
    circuit_name: String,
    args: Opt<rquickjs::Array<'js>>,
) -> rquickjs::Result<Promise<'js>> {
    let args = circuit_args(&ctx, args.0)?;
    let session = super::session(&ctx)?;
    // The scope is the one active when script made the call, not when
    // the future next runs: a `scopedTx` callback's later calls are
    // still made while its scope is open.
    let scope = current_scope(&ctx);
    let work = ferrijs::host::scoped(&ctx, async move {
        Box::pin(invoke_circuit(&session, &deployed_id, &circuit_name, args, scope)).await
    });
    super::promise(&ctx, work, |ctx, outcome: CircuitOutcome| {
        let obj = rquickjs::Object::new(ctx.clone())?;
        obj.set("circuit", outcome.circuit.as_str())?;
        obj.set("address", outcome.address.as_str())?;
        obj.set("txHash", outcome.tx_hash.as_str())?;
        obj.set("blockHeight", super::to_js(ctx, &outcome.block_height)?)?;
        obj.set("result", typed_to_js(ctx, &outcome.result, &outcome.result_type)?)?;
        Ok(obj.into_value())
    })
}

/// A circuit's positional arguments as the executor takes them: nothing,
/// the one value, or the list.
fn circuit_args<'js>(ctx: &Ctx<'js>, args: Option<rquickjs::Array<'js>>) -> rquickjs::Result<RuntimeValue> {
    let Some(args) = args else {
        return Ok(RuntimeValue::Null);
    };
    let mut values = Vec::with_capacity(args.len());
    for arg in args.iter::<rquickjs::Value<'js>>() {
        values.push(js_to_runtime(ctx, arg?).map_err(|e| super::throw(ctx, e))?);
    }
    Ok(match values.len() {
        0 => RuntimeValue::Null,
        1 => values.pop().unwrap_or(RuntimeValue::Null),
        _ => RuntimeValue::Array(values),
    })
}

fn read_ledger<'js>(
    ctx: Ctx<'js>,
    deployed_id: String,
    field: String,
) -> rquickjs::Result<Promise<'js>> {
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { read_ledger_field(&session, &deployed_id, &field).await },
        |ctx, (value, storage): (RuntimeValue, Storage)| ledger_to_js(ctx, &value, &storage),
    )
}

async fn read_ledger_field(
    session: &ReplSession,
    deployed_id: &str,
    field: &str,
) -> Result<(RuntimeValue, Storage)> {
    use moonproof_codegen_core::load_typed_contract_ir;
    use moonproof_contracts::query_full;

    let deployed = session
        .deployed(deployed_id)
        .ok_or_else(|| anyhow!("unknown deployed contract id `{deployed_id}`"))?;
    let ir_entry = session
        .ir(&deployed.ir_id)
        .ok_or_else(|| anyhow!("deployed contract refers to missing IR `{}`", deployed.ir_id))?;
    let typed = load_typed_contract_ir(&ir_entry.name, &ir_entry.contract_dir)
        .with_context(|| format!("loading typed IR for `{}`", ir_entry.name))?;
    let declared = typed
        .runtime_ir
        .ledger
        .iter()
        .find(|f| f.name == field)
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
    let state = query_full(&*deployed.providers, &deployed.address)
        .await
        .map_err(|e| anyhow!("fetch contract state for `{field}`: {e}"))?;
    let value = moonproof_testkit::read_ledger_field(&state, declared)
        .map_err(|e| anyhow!("read field `{field}`: {e}"))?;
    Ok((value, declared.storage.clone()))
}

struct CircuitOutcome {
    circuit: String,
    address: String,
    tx_hash: String,
    block_height: u64,
    result: RuntimeValue,
    result_type: TypeDescriptor,
}

async fn invoke_circuit(
    session: &ReplSession,
    deployed_id: &str,
    circuit_name: &str,
    encoded_args: RuntimeValue,
    scope_ctx: Option<ConsoleScopedCtx>,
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

    let result_type = circuit_def.result_type.clone();
    let providers = deployed.providers.clone();
    let exec = deployed.executable.clone();
    let address = deployed.address;
    // A call inside a `scopedTx` only queues; the scope holds the turn.
    let _turn = match scope_ctx {
        None => Some(session.signing_turn().await?),
        Some(_) => None,
    };
    let submit_ctx = session.submit_context().await?;

    let mut rng = session.next_rng();
    let mut rng2 = session.next_rng();
    // If a `scopedTx` was active when script made this call, route it
    // through `call_with_optional_scope` so the unproven tx merges into
    // the scope's queue instead of submitting directly.
    let outcome = {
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
            initial_private_state: Some(
                deployed
                    .private_state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone(),
            ),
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
            outcome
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
            outcome
        }
    };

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
    let private = &outcome.unsubmitted.result.private;
    *deployed
        .private_state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = private.next_private_state.clone();
    Ok(CircuitOutcome {
        circuit: circuit_name.to_owned(),
        address: format!("0x{}", hex::encode(address.0 .0)),
        tx_hash,
        block_height,
        result: private.result.clone(),
        result_type,
    })
}
