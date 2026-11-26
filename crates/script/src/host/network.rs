//! `network.*`: the network the session talks to, every configured one,
//! and switching.

use ferrijs::rquickjs::{self, Ctx, Function, Value};
use moonproof_session::session::{self as core, NetworkView};

use super::{install_namespace, shown, throw};

pub fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let current = Function::new(ctx.clone(), |ctx: Ctx<'js>| -> rquickjs::Result<Value<'js>> {
        let network = super::session(&ctx)?.network().map_err(|e| throw(&ctx, e))?;
        shown(&ctx, &NetworkView::from(&network))
    })?;
    let list = Function::new(ctx.clone(), |ctx: Ctx<'js>| -> rquickjs::Result<Value<'js>> {
        shown(&ctx, &core::networks().map_err(|e| throw(&ctx, e))?)
    })?;
    let use_network = Function::new(ctx.clone(), |ctx: Ctx<'js>, name: String| -> rquickjs::Result<Value<'js>> {
        let network = super::session(&ctx)?.use_network(&name).map_err(|e| throw(&ctx, e))?;
        shown(&ctx, &NetworkView::from(&network))
    })?;
    install_namespace(ctx, "network", &[("current", current), ("list", list), ("use", use_network)])
}
