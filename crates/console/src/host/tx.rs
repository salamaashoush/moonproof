//! `tx(hash)` — fetch + decode a finalized transaction by hash.
//!
//! Mirrors `moonproof tx <hash>`: queries the active network's
//! indexer for the transaction at `hash` and resolves to a JS object
//! with the same fields the CLI prints. Bound as a top-level global so
//! REPL scripts can write `await tx(h)` directly.

use anyhow::{anyhow, Result};
use ferrijs::rquickjs::{self, Ctx, Function, Promise};
use moonproof_indexer_client::{
    HttpIndexerClient, PublicDataProvider, Transaction, TransactionOffset,
};

use crate::session::ReplSession;

pub fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    ctx.globals().set("tx", Function::new(ctx.clone(), tx)?)
}

fn tx<'js>(ctx: Ctx<'js>, hash: String) -> rquickjs::Result<Promise<'js>> {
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
