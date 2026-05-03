//! `tx(hash)` — fetch + decode a finalized transaction by hash.
//!
//! Mirrors `moonproof tx <hash>`: queries the active network's
//! indexer for the transaction at `hash`, returns a JS object with
//! the same fields the CLI prints. Bound as a top-level global so
//! REPL scripts can write `await tx(h).then(...)` directly.

use anyhow::{anyhow, Context as _, Result};
use moonproof_indexer_client::{HttpIndexerClient, PublicDataProvider, TransactionOffset};
use rquickjs::{Array, Ctx, Function, Object};

use crate::session::ReplSession;

use super::throw;

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let session_cap = session.clone();
    let tx = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, hash: String| -> rquickjs::Result<Object<'js>> {
            let json = match fetch_tx(&session_cap, &hash) {
                Ok(v) => v,
                Err(e) => return Err(throw(&ctx, e)),
            };
            tx_to_js(ctx, &json)
        },
    )?;
    ctx.globals().set("tx", tx)?;
    Ok(())
}

fn fetch_tx(session: &ReplSession, hash: &str) -> Result<serde_json::Value> {
    let net = session.ensure_network()?;
    let client = HttpIndexerClient::new(&net.indexer_http)
        .map_err(|e| anyhow!("build indexer client: {e}"))?;
    let normalized = hash.trim_start_matches("0x").to_owned();
    let txs = session.runtime().block_on(async {
        client
            .transactions(TransactionOffset::Hash(normalized.clone()))
            .await
            .map_err(|e| anyhow!("indexer query failed: {e}"))
    })?;
    let tx = txs
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("no transaction at hash {hash} on network `{}`", net.name))?;
    serde_json::to_value(&tx).context("serializing tx to JSON")
}

fn tx_to_js<'js>(ctx: Ctx<'js>, value: &serde_json::Value) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;
    if let serde_json::Value::Object(map) = value {
        for (k, v) in map {
            obj.set(k.as_str(), runtime_to_js(&ctx, v)?)?;
        }
    }
    Ok(obj)
}

fn runtime_to_js<'js>(
    ctx: &Ctx<'js>,
    value: &serde_json::Value,
) -> rquickjs::Result<rquickjs::Value<'js>> {
    match value {
        serde_json::Value::Null => Ok(rquickjs::Value::new_null(ctx.clone())),
        serde_json::Value::Bool(b) => Ok(rquickjs::Value::new_bool(ctx.clone(), *b)),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                if i.abs() < 2i64.pow(53) {
                    Ok(rquickjs::Value::new_int(ctx.clone(), i as i32))
                } else {
                    let big: rquickjs::Function = ctx.globals().get("BigInt")?;
                    let result: rquickjs::BigInt = big.call((i.to_string(),))?;
                    Ok(result.into_value())
                }
            } else if let Some(f) = n.as_f64() {
                Ok(rquickjs::Value::new_float(ctx.clone(), f))
            } else {
                Ok(rquickjs::Value::new_undefined(ctx.clone()))
            }
        }
        serde_json::Value::String(s) => {
            let js = rquickjs::String::from_str(ctx.clone(), s)?;
            Ok(js.into_value())
        }
        serde_json::Value::Array(arr) => {
            let js_arr = Array::new(ctx.clone())?;
            for (i, item) in arr.iter().enumerate() {
                js_arr.set(i, runtime_to_js(ctx, item)?)?;
            }
            Ok(js_arr.into_value())
        }
        serde_json::Value::Object(map) => {
            let obj = Object::new(ctx.clone())?;
            for (k, v) in map {
                obj.set(k.as_str(), runtime_to_js(ctx, v)?)?;
            }
            Ok(obj.into_value())
        }
    }
}
