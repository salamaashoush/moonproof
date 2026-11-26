//! `wallet.*`: the session wallet's address, balances, coins, transfers,
//! the local-chain faucet, DUST registration, message signing and its
//! transaction history, each the core session's operation.

use anyhow::anyhow;
use ferrijs::rquickjs::{self, function::Opt, Ctx, Function, Promise, Value};
use moonproof_session::session as core;

use super::{install_namespace, shown, throw};

pub fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    install_namespace(
        ctx,
        "wallet",
        &[
            ("address", Function::new(ctx.clone(), address)?),
            ("account", Function::new(ctx.clone(), account)?),
            ("balance", Function::new(ctx.clone(), balance)?),
            ("sync", Function::new(ctx.clone(), sync)?),
            ("coins", Function::new(ctx.clone(), coins)?),
            ("transfer", Function::new(ctx.clone(), transfer)?),
            ("faucet", Function::new(ctx.clone(), faucet)?),
            ("registerDust", Function::new(ctx.clone(), register_dust)?),
            ("sign", Function::new(ctx.clone(), sign)?),
            ("verify", Function::new(ctx.clone(), verify)?),
            ("history", Function::new(ctx.clone(), history)?),
        ],
    )
}

fn address(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.address().await }, |ctx, v| shown(ctx, &v))
}

fn account(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.account().await }, |ctx, v| shown(ctx, &v))
}

fn balance(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.balance().await }, |ctx, v| shown(ctx, &v))
}

fn sync(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.sync().await }, |ctx, ()| Ok(Value::new_bool(ctx.clone(), true)))
}

fn coins(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.coins().await }, |ctx, v| shown(ctx, &v))
}

fn history(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.history().await }, |ctx, v| shown(ctx, &v))
}

fn transfer<'js>(ctx: Ctx<'js>, address: String, amount: Value<'js>, token: Opt<String>) -> rquickjs::Result<Promise<'js>> {
    let amount = amount_of(&ctx, &amount)?;
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { session.transfer(&address, amount, token.0.as_deref()).await },
        |ctx, v| shown(ctx, &v),
    )
}

fn faucet<'js>(ctx: Ctx<'js>, amount: Opt<Value<'js>>) -> rquickjs::Result<Promise<'js>> {
    let amount = match amount.0.filter(|v| !v.is_undefined()) {
        Some(v) => Some(amount_of(&ctx, &v)?),
        None => None,
    };
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.faucet(amount).await }, |ctx, v| shown(ctx, &v))
}

fn register_dust(ctx: Ctx<'_>) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.register_dust().await }, |ctx, v| shown(ctx, &v))
}

fn sign<'js>(ctx: Ctx<'js>, message: String, encoding: Opt<String>) -> rquickjs::Result<Promise<'js>> {
    if encoding.0.as_deref() == Some("file") {
        ferrijs::std::permissions::check_read(&ctx, std::path::Path::new(&message))?;
    }
    let payload = core::message_bytes(&message, encoding.0.as_deref()).map_err(|e| throw(&ctx, e))?;
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.sign(&payload).await }, |ctx, v| shown(ctx, &v))
}

fn verify(
    ctx: Ctx<'_>,
    message: String,
    signature_hex: String,
    verifying_key_hex: String,
    encoding: Opt<String>,
    scheme: Opt<String>,
) -> rquickjs::Result<bool> {
    if encoding.0.as_deref() == Some("file") {
        ferrijs::std::permissions::check_read(&ctx, std::path::Path::new(&message))?;
    }
    let payload = core::message_bytes(&message, encoding.0.as_deref()).map_err(|e| throw(&ctx, e))?;
    core::verify(&payload, &signature_hex, &verifying_key_hex, scheme.0.as_deref()).map_err(|e| throw(&ctx, e))
}

/// An amount from a number, a bigint or a decimal string.
fn amount_of<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> rquickjs::Result<u128> {
    match super::json_bridge::js_to_runtime(ctx, value.clone()).map_err(|e| throw(ctx, e))? {
        moonproof_runtime_ir::RuntimeValue::Int(n) => {
            u128::try_from(n).map_err(|_| throw(ctx, anyhow!("an amount is not negative")))
        },
        moonproof_runtime_ir::RuntimeValue::String(s) => {
            s.trim().trim_end_matches('n').parse().map_err(|e| throw(ctx, anyhow!("amount `{s}`: {e}")))
        },
        other => Err(throw(ctx, anyhow!("an amount is a number, a bigint or a decimal string, not {other}"))),
    }
}
