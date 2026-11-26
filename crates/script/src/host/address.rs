//! `address.*`: taking unshielded and shielded addresses apart, and
//! encoding one for a network.

use ferrijs::rquickjs::{self, function::Opt, Ctx, Function, Value};
use moonproof_session::session as core;

use super::{install_namespace, shown, throw};

pub fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let parse_unshielded = Function::new(ctx.clone(), |ctx: Ctx<'js>, address: String| -> rquickjs::Result<Value<'js>> {
        shown(&ctx, &core::parse_unshielded(&address).map_err(|e| throw(&ctx, e))?)
    })?;
    let parse_shielded = Function::new(ctx.clone(), |ctx: Ctx<'js>, address: String| -> rquickjs::Result<Value<'js>> {
        shown(&ctx, &core::parse_shielded(&address).map_err(|e| throw(&ctx, e))?)
    })?;
    let format_unshielded = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, hex: String, network: Opt<String>| -> rquickjs::Result<String> {
            super::session(&ctx)?
                .format_unshielded(&hex, network.0.as_deref())
                .map_err(|e| throw(&ctx, e))
        },
    )?;
    install_namespace(
        ctx,
        "address",
        &[
            ("parseUnshielded", parse_unshielded),
            ("formatUnshielded", format_unshielded),
            ("parseShielded", parse_shielded),
        ],
    )
}
