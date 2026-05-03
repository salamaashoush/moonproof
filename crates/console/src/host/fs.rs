//! `fs.*` — minimal file I/O surface for REPL scripts.
//!
//! Restricted to the operations scripts actually need: read/write
//! UTF-8 text, read/write JSON (round-tripped through `serde_json`),
//! and an existence check. No directory mutations, no streaming —
//! scripts wanting more shell out via `bun run` and friends.
//!
//! Errors include the path so the surfaced message points at the
//! offending file rather than a bare OS code.

use anyhow::{Context as _, Result};
use rquickjs::{Ctx, Function, Object};

use super::{install_namespace, throw};

pub fn install<'js>(ctx: &Ctx<'js>) -> Result<()> {
    let read_file = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, path: String| -> rquickjs::Result<String> {
            std::fs::read_to_string(&path)
                .with_context(|| format!("reading {path}"))
                .map_err(|e| throw(&ctx, e))
        },
    )?;

    let write_file = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, path: String, body: String| -> rquickjs::Result<()> {
            std::fs::write(&path, body.as_bytes())
                .with_context(|| format!("writing {path}"))
                .map_err(|e| throw(&ctx, e))
        },
    )?;

    let read_json = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, path: String| -> rquickjs::Result<rquickjs::Value<'js>> {
            let text = match std::fs::read_to_string(&path) {
                Ok(s) => s,
                Err(e) => return Err(throw(&ctx, anyhow::anyhow!("reading {path}: {e}"))),
            };
            let parser: rquickjs::Function = ctx.globals().get::<_, Object>("JSON")?.get("parse")?;
            parser.call((text,))
        },
    )?;

    let write_json = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, path: String, value: rquickjs::Value<'js>| -> rquickjs::Result<()> {
            let s = match ctx.json_stringify(value)? {
                Some(s) => s.to_string()?,
                None => "null".to_owned(),
            };
            std::fs::write(&path, s.as_bytes())
                .with_context(|| format!("writing {path}"))
                .map_err(|e| throw(&ctx, e))
        },
    )?;

    let exists = Function::new(
        ctx.clone(),
        |_ctx: Ctx<'js>, path: String| -> rquickjs::Result<bool> {
            Ok(std::path::Path::new(&path).exists())
        },
    )?;

    install_namespace(
        ctx,
        "fs",
        &[
            ("readFile", read_file),
            ("writeFile", write_file),
            ("readJson", read_json),
            ("writeJson", write_json),
            ("exists", exists),
        ],
    )
    .context("binding fs host fns")?;
    Ok(())
}
