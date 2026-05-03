//! `address.*` — bech32 round-trip helpers for unshielded + shielded
//! addresses. Routes through the `moonproof_wallet::address` types so
//! the format stays in lock-step with the wallet crate.
//!
//! Networks default to the active session's network id (resolved
//! lazily); explicit override via the optional `network` argument
//! using the canonical labels (`mainnet` / `testnet` / `devnet` /
//! `undeployed` / `preview` / `preprod`).

use anyhow::{anyhow, Context as _, Result};
use moonproof_wallet::abstractions::NetworkId;
use moonproof_wallet::address::{ShieldedAddress, UnshieldedAddress};
use rquickjs::{function::Opt, Ctx, Function, Object};

use crate::session::ReplSession;

use super::{install_namespace, throw};

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let parse_unshielded = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, addr: String| -> rquickjs::Result<Object<'js>> {
            let parsed = match UnshieldedAddress::parse(&addr) {
                Ok(p) => p,
                Err(e) => return Err(throw(&ctx, anyhow!("parse unshielded: {e}"))),
            };
            let obj = Object::new(ctx.clone())?;
            obj.set("kind", "unshielded")?;
            obj.set("hex", hex::encode(parsed.0))?;
            Ok(obj)
        },
    )?;

    let format_unshielded = {
        let session = session.clone();
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, hex_str: String, network: Opt<String>| -> rquickjs::Result<String> {
                let net = match resolve_network(&session, network.0.as_deref()) {
                    Ok(n) => n,
                    Err(e) => return Err(throw(&ctx, e)),
                };
                let parsed = match UnshieldedAddress::from_hex(&hex_str) {
                    Ok(p) => p,
                    Err(e) => return Err(throw(&ctx, anyhow!("from_hex: {e}"))),
                };
                let encoded = parsed
                    .encode(&net)
                    .map_err(|e| throw(&ctx, anyhow!("encode: {e}")))?;
                encoded
                    .to_string()
                    .map_err(|e| throw(&ctx, anyhow!("encode bech32: {e}")))
            },
        )?
    };

    let parse_shielded = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, addr: String| -> rquickjs::Result<Object<'js>> {
            let parsed = match ShieldedAddress::parse(&addr) {
                Ok(p) => p,
                Err(e) => return Err(throw(&ctx, anyhow!("parse shielded: {e}"))),
            };
            let obj = Object::new(ctx.clone())?;
            obj.set("kind", "shielded")?;
            obj.set("coinPublicKeyHex", hex::encode(parsed.coin_public_key.0))?;
            obj.set(
                "encryptionPublicKeyHex",
                hex::encode(parsed.encryption_public_key.0),
            )?;
            Ok(obj)
        },
    )?;

    install_namespace(
        ctx,
        "address",
        &[
            ("parseUnshielded", parse_unshielded),
            ("formatUnshielded", format_unshielded),
            ("parseShielded", parse_shielded),
        ],
    )
    .context("binding address host fns")?;
    Ok(())
}

fn resolve_network(session: &ReplSession, override_label: Option<&str>) -> Result<NetworkId> {
    if let Some(label) = override_label {
        return Ok(NetworkId::from_label(label));
    }
    let net = session.ensure_network()?;
    Ok(NetworkId::from_label(&net.network_id.to_string()))
}
