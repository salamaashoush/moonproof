//! Host function modules wired into the QuickJS context at session
//! start. Each submodule installs one JS namespace — `wallet.*`,
//! `network.*`, etc. — backed by Rust closures that delegate to the
//! shared [`crate::session::ReplSession`].
//!
//! Closures returning composite JS values (`Object`, `Array`, …)
//! delegate to a free fn with an explicit `<'js>` lifetime so the
//! input `Ctx<'js>` and the return value's lifetime are bound by the
//! same name. Trying to write the body inline as
//! `move |ctx: Ctx<'_>| -> Result<Object<'_>>` produces two
//! independent anonymous lifetimes that rquickjs's
//! `IntoJsFunc<'js, _>` impl can't unify.

use anyhow::{Context as _, Result};
use rquickjs::{Ctx, Exception, Function, Object};

use crate::session::ReplSession;

mod address;
mod bytes;
mod call;
mod contracts;
mod fs;
pub(crate) mod json_bridge;
mod maintenance;
mod network;
mod path;
mod process;
pub(super) mod prove;
mod rng;
mod runtime;
mod scoped;
mod tx;
mod wallet;

/// Bind every host namespace into `ctx`. Called once at engine boot
/// after the JS preamble has loaded. The `'js` lifetime threads
/// through every namespace's `install` so closure inputs and
/// returned JS values stay tied to the same `Ctx`.
pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    wallet::install(ctx, session.clone()).context("installing wallet host fns")?;
    network::install(ctx, session.clone()).context("installing network host fns")?;
    contracts::install(ctx, session.clone()).context("installing contracts host fns")?;
    call::install(ctx, session.clone()).context("installing circuit-call host fns")?;
    tx::install(ctx, session.clone()).context("installing tx host fns")?;
    prove::install(ctx, session.clone()).context("installing prove host fns")?;
    address::install(ctx, session.clone()).context("installing address host fns")?;
    process::install(ctx, session.clone()).context("installing process host fns")?;
    rng::install(ctx, session.clone()).context("installing rng host fns")?;
    maintenance::install(ctx, session.clone()).context("installing maintenance host fns")?;
    scoped::install(ctx, session.clone()).context("installing scopedTx host fn")?;
    runtime::install(ctx, session).context("installing runtime host fns")?;
    fs::install(ctx).context("installing fs host fns")?;
    path::install(ctx).context("installing path host fns")?;
    bytes::install(ctx).context("installing bytes host fns")?;
    Ok(())
}

/// Install `globals[name] = { method_a, method_b, … }`. Each fn is
/// stored under the namespace object so the preamble's wrapper can
/// reach it via `globalThis[ns][method]`.
pub(crate) fn install_namespace<'js>(
    ctx: &Ctx<'js>,
    name: &str,
    methods: &[(&str, Function<'js>)],
) -> Result<()> {
    let ns = Object::new(ctx.clone())?;
    for (method, func) in methods {
        ns.set(*method, func.clone())?;
    }
    ctx.globals().set(name, ns)?;
    Ok(())
}

/// Convert a Rust error into a JS `Error` that propagates as an
/// uncaught exception out of the current eval. Constructed via
/// `Exception::from_message` so the surfaced object is a real
/// `Error` instance the REPL can render through `caught.message()`
/// rather than rquickjs's debug print of a raw string value.
pub(crate) fn throw(ctx: &Ctx<'_>, err: anyhow::Error) -> rquickjs::Error {
    let message = format!("{err:#}");
    match Exception::from_message(ctx.clone(), &message) {
        Ok(exc) => ctx.throw(exc.into()),
        Err(e) => e,
    }
}
