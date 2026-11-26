//! A deployed contract's maintenance transactions, reached as
//! `c.circuitMaintenanceTx[<id>].{removeVerifierKey, insertVerifierKey}`
//! and `c.contractMaintenanceTx.replaceAuthority`. The names and shapes
//! follow midnight-js (`packages/contracts/src/tx-interfaces.ts`) so a
//! script written against it needs no rename here.

use std::sync::Arc;

use anyhow::{anyhow, Context as _, Result};
use ferrijs::rquickjs::{self, Ctx, Promise, Value};
use moonproof_contracts::tx_interfaces::{
    CircuitMaintenanceTx, ContractMaintenanceTx, MaintenanceOptions,
};
use moonproof_contracts::types::{CircuitId, FinalizedTxData, VerifierKey};

use crate::session::{ReplSession, SubmitContext};

use super::FinalizedView;

pub(super) fn remove_vk<'js>(
    ctx: Ctx<'js>,
    deployed_id: String,
    circuit_name: String,
) -> rquickjs::Result<Promise<'js>> {
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { remove_verifier_key(&session, &deployed_id, &circuit_name).await },
        finalized_to_js,
    )
}

pub(super) fn insert_vk<'js>(
    ctx: Ctx<'js>,
    deployed_id: String,
    circuit_name: String,
    vk_input: Value<'js>,
) -> rquickjs::Result<Promise<'js>> {
    let session = super::session(&ctx)?;
    let bytes = super::prove::value_to_bytes(&ctx, &vk_input)?;
    super::promise(
        &ctx,
        async move { insert_verifier_key(&session, &deployed_id, &circuit_name, &bytes).await },
        finalized_to_js,
    )
}

pub(super) fn replace_authority<'js>(
    ctx: Ctx<'js>,
    deployed_id: String,
    key_input: Value<'js>,
) -> rquickjs::Result<Promise<'js>> {
    let session = super::session(&ctx)?;
    let bytes = super::prove::value_to_bytes(&ctx, &key_input)?;
    super::promise(
        &ctx,
        async move { replace_authority_op(&session, &deployed_id, &bytes).await },
        finalized_to_js,
    )
}

async fn build_maintenance_options(session: &ReplSession) -> Result<MaintenanceOptions> {
    let SubmitContext {
        current_time,
        network_id,
        fee_balancing,
        ..
    } = session.submit_context().await?;
    Ok(MaintenanceOptions {
        current_time,
        network_id,
        fee_balancing: Some(fee_balancing),
    })
}

async fn remove_verifier_key(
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
    let _turn = session.signing_turn().await?;
    let opts = build_maintenance_options(session).await?;
    let mut rng = session.next_rng();
    let tx = CircuitMaintenanceTx::new(providers, address, circuit_id);
    tx.remove_verifier_key(&mut rng, opts)
        .await
        .with_context(|| format!("removeVerifierKey({circuit_name})"))
}

async fn insert_verifier_key(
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
    let _turn = session.signing_turn().await?;
    let opts = build_maintenance_options(session).await?;
    let mut rng = session.next_rng();
    let tx = CircuitMaintenanceTx::new(providers, address, circuit_id);
    tx.insert_verifier_key(&mut rng, new_vk, opts)
        .await
        .with_context(|| format!("insertVerifierKey({circuit_name})"))
}

async fn replace_authority_op(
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
    let new_authority = moonproof_ledger::signatures::schnorr_signing_key(sk_bytes)
        .map_err(|e| anyhow!("SigningKey::from_bytes: {e}"))?;
    let _turn = session.signing_turn().await?;
    let opts = build_maintenance_options(session).await?;
    let mut rng = session.next_rng();
    let tx = ContractMaintenanceTx::new(providers, address);
    tx.replace_authority(&mut rng, new_authority, opts)
        .await
        .context("replaceAuthority")
}

fn finalized_to_js<'js>(ctx: &Ctx<'js>, data: FinalizedTxData) -> rquickjs::Result<Value<'js>> {
    super::to_js(ctx, &FinalizedView::from(&data))
}
