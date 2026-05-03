//! Maintenance host fns — `circuitMaintenanceTx[circuitId]` and
//! `contractMaintenanceTx`.
//!
//! Bound under hidden `__*` globals; the JS preamble's
//! `__wrapDeployed` exposes them through the deployed-contract Proxy
//! at the upstream-mirroring paths
//! `c.circuitMaintenanceTx[<id>].{removeVerifierKey, insertVerifierKey}`
//! and `c.contractMaintenanceTx.replaceAuthority`. API names and
//! shapes follow midnight-js
//! (`packages/contracts/src/tx-interfaces.ts`) so a script written
//! against upstream needs no rename when run against moonproof.

use std::sync::Arc;

use anyhow::{anyhow, Context as _, Result};
use midnight_base_crypto::signatures::SigningKey;
use moonproof_runtime::tx_interfaces::{
    CircuitMaintenanceTx, ContractMaintenanceTx, MaintenanceOptions,
};
use moonproof_runtime::types::{CircuitId, FinalizedTxData, VerifierKey};
use rquickjs::{Ctx, Function, Object};

use crate::session::{ReplSession, SubmitContext};

use super::throw;

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let session_remove = session.clone();
    let remove_vk = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              deployed_id: String,
              circuit_name: String|
              -> rquickjs::Result<Object<'js>> {
            let outcome = match remove_verifier_key(&session_remove, &deployed_id, &circuit_name) {
                Ok(o) => o,
                Err(e) => return Err(throw(&ctx, e)),
            };
            finalized_to_js(ctx, outcome)
        },
    )?;
    ctx.globals().set("__circuitMaintenanceRemoveVk", remove_vk)?;

    let session_insert = session.clone();
    let insert_vk = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              deployed_id: String,
              circuit_name: String,
              vk_input: rquickjs::Value<'js>|
              -> rquickjs::Result<Object<'js>> {
            let bytes = match super::prove::value_to_bytes_pub(&vk_input) {
                Ok(b) => b,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let outcome = match insert_verifier_key(
                &session_insert,
                &deployed_id,
                &circuit_name,
                &bytes,
            ) {
                Ok(o) => o,
                Err(e) => return Err(throw(&ctx, e)),
            };
            finalized_to_js(ctx, outcome)
        },
    )?;
    ctx.globals().set("__circuitMaintenanceInsertVk", insert_vk)?;

    let session_authority = session.clone();
    let replace_authority = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>,
              deployed_id: String,
              key_input: rquickjs::Value<'js>|
              -> rquickjs::Result<Object<'js>> {
            let bytes = match super::prove::value_to_bytes_pub(&key_input) {
                Ok(b) => b,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let outcome = match replace_authority_op(&session_authority, &deployed_id, &bytes) {
                Ok(o) => o,
                Err(e) => return Err(throw(&ctx, e)),
            };
            finalized_to_js(ctx, outcome)
        },
    )?;
    ctx.globals()
        .set("__contractMaintenanceReplaceAuthority", replace_authority)?;
    Ok(())
}

fn build_maintenance_options(session: &ReplSession) -> Result<MaintenanceOptions> {
    let SubmitContext {
        current_time,
        network_id,
        fee_balancing,
        ..
    } = session.submit_context()?;
    Ok(MaintenanceOptions {
        current_time,
        network_id,
        fee_balancing: Some(fee_balancing),
    })
}

fn remove_verifier_key(
    session: &ReplSession,
    deployed_id: &str,
    circuit_name: &str,
) -> Result<FinalizedTxData> {
    let deployed = session
        .deployed(deployed_id)
        .ok_or_else(|| anyhow!("unknown deployed contract id `{deployed_id}`"))?;
    let providers: Arc<_> = deployed.providers.clone();
    let address = deployed.address;
    let circuit_id = CircuitId::new(circuit_name.to_owned());
    let opts = build_maintenance_options(session)?;
    let mut rng = session.next_rng();
    let tx = CircuitMaintenanceTx::new(providers, address, circuit_id);
    session
        .runtime()
        .block_on(async move { tx.remove_verifier_key(&mut rng, Some(opts)).await })
        .with_context(|| format!("removeVerifierKey({circuit_name})"))
}

fn insert_verifier_key(
    session: &ReplSession,
    deployed_id: &str,
    circuit_name: &str,
    vk_bytes: &[u8],
) -> Result<FinalizedTxData> {
    let deployed = session
        .deployed(deployed_id)
        .ok_or_else(|| anyhow!("unknown deployed contract id `{deployed_id}`"))?;
    let providers = deployed.providers.clone();
    let address = deployed.address;
    let circuit_id = CircuitId::new(circuit_name.to_owned());
    // VerifierKey is the tagged-serialized byte form; the runtime
    // deserializes it internally inside `submit_insert_verifier_key_tx`.
    let new_vk = VerifierKey(vk_bytes.to_vec());
    let opts = build_maintenance_options(session)?;
    let mut rng = session.next_rng();
    let tx = CircuitMaintenanceTx::new(providers, address, circuit_id);
    session
        .runtime()
        .block_on(async move { tx.insert_verifier_key(&mut rng, new_vk, Some(opts)).await })
        .with_context(|| format!("insertVerifierKey({circuit_name})"))
}

fn replace_authority_op(
    session: &ReplSession,
    deployed_id: &str,
    sk_bytes: &[u8],
) -> Result<FinalizedTxData> {
    let deployed = session
        .deployed(deployed_id)
        .ok_or_else(|| anyhow!("unknown deployed contract id `{deployed_id}`"))?;
    let providers = deployed.providers.clone();
    let address = deployed.address;
    if sk_bytes.len() != 32 {
        return Err(anyhow!(
            "replaceAuthority signing key must be 32 bytes; got {}",
            sk_bytes.len()
        ));
    }
    let new_authority = SigningKey::from_bytes(sk_bytes)
        .map_err(|e| anyhow!("SigningKey::from_bytes: {e}"))?;
    let opts = build_maintenance_options(session)?;
    let mut rng = session.next_rng();
    let tx = ContractMaintenanceTx::new(providers, address);
    session
        .runtime()
        .block_on(async move { tx.replace_authority(&mut rng, new_authority, Some(opts)).await })
        .context("replaceAuthority")
}

fn finalized_to_js<'js>(
    ctx: Ctx<'js>,
    data: FinalizedTxData,
) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    obj.set("txHash", data.tx_hash.as_str().to_owned())?;
    obj.set("blockHash", data.block_hash.as_str().to_owned())?;
    obj.set("blockHeight", data.block_height)?;
    Ok(obj)
}
