//! `wallet.*` host functions: address, balance, sync.
//!
//! Closures returning `Object<'js>` bind their input `Ctx<'js>` and
//! return value to the **same** named lifetime so rquickjs's
//! `IntoJsFunc<'js, _>` impl resolves cleanly. Mirrors the pattern
//! the rquickjs `iterable.rs` source uses for nested object-returning
//! closures: introduce `'js` on the surrounding fn and write the
//! closure as `move |ctx: Ctx<'js>| -> Result<Object<'js>>`.

use anyhow::{Context as _, Result};
use moonproof_wallet::TokenType;
use rquickjs::{BigInt, Ctx, Function, Object};

use crate::session::ReplSession;

use super::{install_namespace, throw};

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let address = {
        let session = session.clone();
        Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
            let s = session.ensure_wallet().map_err(|e| throw(&ctx, e))?;
            Ok::<String, rquickjs::Error>(s.wallet.bech32_address.clone())
        })?
    };

    let balance = {
        let session = session.clone();
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>| -> rquickjs::Result<Object<'js>> {
                let wallet = session.ensure_wallet().map_err(|e| throw(&ctx, e))?;
                let synced = session.ensure_synced().map_err(|e| throw(&ctx, e))?;
                let native = TokenType::new("native");
                let night = synced.unshielded.balance_for(&native);
                let dust = moonproof_wallet::dust_wallet_balance(
                    &synced.dust,
                    synced.chain_tip_ts(),
                );
                let shielded = moonproof_wallet::shielded::wallet_balance(
                    &synced.shielded,
                    &wallet.wallet.zswap_secret_keys(),
                );

                let obj = Object::new(ctx.clone())?;
                obj.set("address", wallet.wallet.bech32_address.clone())?;
                obj.set("network", wallet.network.name.clone())?;
                obj.set("nightAvailable", u128_to_bigint(&ctx, night.available)?)?;
                obj.set("nightPending", u128_to_bigint(&ctx, night.pending)?)?;
                obj.set("dustAvailable", u128_to_bigint(&ctx, dust)?)?;

                let shielded_obj = Object::new(ctx.clone())?;
                for (token, summary) in &shielded {
                    let entry = Object::new(ctx.clone())?;
                    entry.set("available", u128_to_bigint(&ctx, summary.available)?)?;
                    entry.set("pending", u128_to_bigint(&ctx, summary.pending)?)?;
                    shielded_obj.set(hex::encode(token.0 .0).as_str(), entry)?;
                }
                obj.set("shielded", shielded_obj)?;
                Ok(obj)
            },
        )?
    };

    let sync = {
        let session = session.clone();
        Function::new(ctx.clone(), move |ctx: Ctx<'js>| {
            session.refresh_sync().map_err(|e| throw(&ctx, e))?;
            Ok::<bool, rquickjs::Error>(true)
        })?
    };

    install_namespace(
        ctx,
        "wallet",
        &[("address", address), ("balance", balance), ("sync", sync)],
    )
    .context("binding wallet host fns")?;
    Ok(())
}

/// `u128 → bigint`. Native wallet amounts (NIGHT, DUST, shielded
/// coin values) routinely exceed `Number.MAX_SAFE_INTEGER`, so the
/// REPL surfaces them as `bigint` to keep arithmetic precise.
/// rquickjs's `BigInt::from_*` only takes 64-bit ints, so we route
/// through the JS `BigInt(decimalString)` constructor for the full
/// 128-bit range.
fn u128_to_bigint<'js>(ctx: &Ctx<'js>, n: u128) -> rquickjs::Result<BigInt<'js>> {
    let ctor: Function<'js> = ctx.globals().get("BigInt")?;
    ctor.call((n.to_string(),))
}
