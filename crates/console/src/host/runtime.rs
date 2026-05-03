//! Runtime helpers: `__sleepMs(ms)` host fn.
//!
//! Drives `tokio::time::sleep` from JS so the preamble's `time.sleep`
//! and `until(...)` helpers can yield without busy-waiting. Bound as
//! an underscore-prefixed global so users prefer the preamble wrappers.
//!
//! Implemented as a synchronous host fn that blocks on `tokio::time::
//! sleep` via the parent runtime handle. The REPL's eval thread
//! parks for the duration; acceptable for a single-user shell. A
//! future move to `AsyncContext` would let multiple in-flight
//! promises race instead.

use std::time::Duration;

use anyhow::{Context as _, Result};
use rquickjs::{Ctx, Function};

use crate::session::ReplSession;

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let sleep = {
        let session = session.clone();
        Function::new(ctx.clone(), move |ms: u64| -> rquickjs::Result<()> {
            // Spawn so the timer future runs on a worker with a live
            // reactor; block_on the JoinHandle on the eval thread.
            let handle = session.runtime();
            let task = handle.spawn(async move {
                tokio::time::sleep(Duration::from_millis(ms)).await;
            });
            let _ = handle.block_on(task);
            Ok(())
        })?
    };
    ctx.globals()
        .set("__sleepMs", sleep)
        .context("binding __sleepMs global")?;
    Ok(())
}
