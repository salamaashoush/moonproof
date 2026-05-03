//! `network.*` host functions: current network identity.
//!
//! Same `'js`-binding shape as [`crate::host::wallet`] — closure
//! input `Ctx<'js>` and return `Object<'js>` thread the surrounding
//! fn's named lifetime so rquickjs's `IntoJsFunc<'js, _>` resolves.

use anyhow::{Context as _, Result};
use rquickjs::{Ctx, Function, Object};

use crate::session::ReplSession;

use super::{install_namespace, throw};

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let current = {
        let session = session.clone();
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>| -> rquickjs::Result<Object<'js>> {
                let net = session.ensure_network().map_err(|e| throw(&ctx, e))?;
                let obj = Object::new(ctx.clone())?;
                obj.set("name", net.name.clone())?;
                obj.set("chainKind", net.chain_kind.clone())?;
                obj.set("indexerHttp", net.indexer_http.clone())?;
                obj.set("nodeWs", net.node_ws.clone())?;
                obj.set(
                    "proofServerUrl",
                    net.proof_server_url.clone().unwrap_or_default(),
                )?;
                Ok(obj)
            },
        )?
    };

    install_namespace(ctx, "network", &[("current", current)])
        .context("binding network host fns")?;
    Ok(())
}
