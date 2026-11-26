//! `tx(hash)`: the finalized transaction at `hash`, as `moonproof tx`
//! prints it; `tx.wait(hash, options?)` polls until it appears.

use std::time::Duration;

use anyhow::anyhow;
use ferrijs::rquickjs::function::Opt;
use ferrijs::rquickjs::{self, Ctx, Function, Object, Promise};

use super::{shown, throw};

pub fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let tx = Function::new(ctx.clone(), tx)?.with_name("tx")?;
    tx.set("wait", Function::new(ctx.clone(), wait)?.with_name("wait")?)?;
    ctx.globals().set("tx", tx)
}

fn tx(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'_>,
    hash: String,
) -> rquickjs::Result<Promise<'_>> {
    let session = super::session(&ctx)?;
    super::promise(&ctx, async move { session.transaction(&hash).await }, |ctx, v| shown(ctx, &v))
}

/// `tx.wait(hash, { intervalMs = 500, timeoutMs = 60000 })`.
fn wait<'js>(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'js>,
    hash: String,
    options: Opt<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
    let options = options.0;
    let millis = |key: &str, default: f64| -> rquickjs::Result<Duration> {
        let ms = match &options {
            Some(obj) => obj.get::<_, Option<f64>>(key)?.unwrap_or(default),
            None => default,
        };
        Duration::try_from_secs_f64(ms / 1000.0).map_err(|e| throw(&ctx, anyhow!("{key}: {e}")))
    };
    let (interval, timeout) = (millis("intervalMs", 500.0)?, millis("timeoutMs", 60_000.0)?);
    let session = super::session(&ctx)?;
    super::promise(
        &ctx,
        async move { session.wait_for_transaction(&hash, interval, timeout).await },
        |ctx, v| shown(ctx, &v),
    )
}
