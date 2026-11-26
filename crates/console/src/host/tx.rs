//! `tx(hash)` — fetch + decode a finalized transaction by hash.
//!
//! Mirrors `moonproof tx <hash>`: queries the active network's
//! indexer for the transaction at `hash` and resolves to a JS object
//! with the same fields the CLI prints. Bound as a top-level global so
//! REPL scripts can write `await tx(h)` directly.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use ferrijs::rquickjs::function::Opt;
use ferrijs::rquickjs::{self, Ctx, Function, Object, Promise};
use moonproof_indexer_client::{
    HttpIndexerClient, PublicDataProvider, Transaction, TransactionOffset,
};

use crate::session::ReplSession;

pub fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let tx = Function::new(ctx.clone(), tx)?.with_name("tx")?;
    tx.set("wait", Function::new(ctx.clone(), wait)?.with_name("wait")?)?;
    ctx.globals().set("tx", tx)
}

/// `tx.wait(hash, { intervalMs = 500, timeoutMs = 60000 })`: polls the
/// indexer until it has the transaction at `hash`, resolving to it as
/// `tx(hash)` does.
fn wait<'js>(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'js>,
    hash: String,
    options: Opt<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
    let options = options.0;
    let option = |key: &str, default: f64| -> rquickjs::Result<f64> {
        match &options {
            Some(obj) => Ok(obj.get::<_, Option<f64>>(key)?.unwrap_or(default)),
            None => Ok(default),
        }
    };
    let interval = Duration::try_from_secs_f64(option("intervalMs", 500.0)? / 1000.0)
        .map_err(|e| super::throw(&ctx, anyhow!("intervalMs: {e}")))?;
    let timeout_ms = option("timeoutMs", 60_000.0)?;
    let timeout = Duration::try_from_secs_f64(timeout_ms / 1000.0)
        .map_err(|e| super::throw(&ctx, anyhow!("timeoutMs: {e}")))?;
    let session = super::session(&ctx)?;
    let work = async move {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(found) = fetch_tx(&session, &hash).await {
                return Ok(found);
            }
            if Instant::now() >= deadline {
                return Err(anyhow!("tx.wait({hash}) timed out after {timeout_ms}ms"));
            }
            tokio::time::sleep(interval).await;
        }
    };
    super::promise(&ctx, work, |ctx, tx| super::to_js(ctx, &tx))
}

fn tx(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'_>,
    hash: String,
) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { fetch_tx(&session, &hash).await },
        |ctx, tx| super::to_js(ctx, &tx),
    )
}

async fn fetch_tx(session: &ReplSession, hash: &str) -> Result<Transaction> {
    let net = session.ensure_network()?;
    let client = HttpIndexerClient::new(&net.indexer_http)
        .map_err(|e| anyhow!("build indexer client: {e}"))?;
    let normalized = hash.trim_start_matches("0x").to_owned();
    let txs = client
        .transactions(TransactionOffset::Hash(normalized))
        .await
        .map_err(|e| anyhow!("indexer query failed: {e}"))?;
    txs.into_iter()
        .next()
        .ok_or_else(|| anyhow!("no transaction at hash {hash} on network `{}`", net.name))
}
