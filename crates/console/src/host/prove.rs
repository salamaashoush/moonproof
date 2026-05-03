//! `prove.*` — circuit `k` extraction, SRS prefetch, ZKIR analysis.
//!
//! These mirror the corresponding `moonproof prove {k,fetch-params,
//! circuit-info}` subcommands. The shared [`ProverEngine`] is built
//! once on first use (lazy via the session) so SRS cache lookups
//! don't pay the env-resolution cost on every call.

use std::sync::{Arc, OnceLock};

use anyhow::{anyhow, Context as _, Result};
use moonproof_prover::{parse_zkir_tagged, ProverEngine, VersionedIr};
use rquickjs::{Ctx, Function, Object};

use crate::session::ReplSession;

use super::{install_namespace, throw};

static SHARED_ENGINE: OnceLock<Arc<ProverEngine>> = OnceLock::new();

fn shared_engine() -> Result<Arc<ProverEngine>> {
    if let Some(e) = SHARED_ENGINE.get() {
        return Ok(e.clone());
    }
    let engine = Arc::new(
        ProverEngine::from_env().context("build ProverEngine (MIDNIGHT_DATA_DIR)")?,
    );
    let _ = SHARED_ENGINE.set(engine.clone());
    Ok(engine)
}

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let k_fn = {
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, ir_input: rquickjs::Value<'js>| -> rquickjs::Result<u32> {
                let bytes = match value_to_bytes(&ir_input) {
                    Ok(b) => b,
                    Err(e) => return Err(throw(&ctx, e)),
                };
                let ir = match parse_zkir_tagged(&bytes[..]) {
                    Ok(v) => v,
                    Err(e) => return Err(throw(&ctx, anyhow!("parse_zkir_tagged: {e}"))),
                };
                Ok(u32::from(ir.k()))
            },
        )?
    };

    let session_fetch = session.clone();
    let fetch_params = Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, k: u32| -> rquickjs::Result<bool> {
            let engine = match shared_engine() {
                Ok(e) => e,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let k_u8 = match u8::try_from(k) {
                Ok(v) => v,
                Err(_) => return Err(throw(&ctx, anyhow!("k must fit in u8 (got {k})"))),
            };
            let result = session_fetch.runtime().block_on(engine.fetch_srs(k_u8));
            match result {
                Ok(()) => Ok(true),
                Err(e) => Err(throw(&ctx, anyhow!("fetch_srs k={k_u8}: {e}"))),
            }
        },
    )?;

    let circuit_info = {
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, json: String| -> rquickjs::Result<Object<'js>> {
                let ir = match ProverEngine::parse_zkir(&json) {
                    Ok(v) => v,
                    Err(e) => return Err(throw(&ctx, anyhow!("parse_zkir JSON: {e}"))),
                };
                let k = ProverEngine::circuit_k(&ir);
                let version = match ir {
                    VersionedIr::V2(_) => "v2",
                    VersionedIr::V3(_) => "v3",
                };
                let obj = Object::new(ctx.clone())?;
                obj.set("k", u32::from(k))?;
                obj.set("version", version)?;
                Ok(obj)
            },
        )?
    };

    install_namespace(
        ctx,
        "prove",
        &[("k", k_fn), ("fetchParams", fetch_params), ("circuitInfo", circuit_info)],
    )
    .context("binding prove host fns")?;
    Ok(())
}

/// Coerce a JS value to a byte buffer. Accepts `Uint8Array`,
/// hex string (with or without `0x` prefix), or a path-shaped
/// string treated as a file to read off disk.
fn value_to_bytes(v: &rquickjs::Value<'_>) -> Result<Vec<u8>> {
    if let Some(obj) = v.as_object() {
        if let Some(typed) = obj.as_typed_array::<u8>() {
            let bytes = typed
                .as_bytes()
                .ok_or_else(|| anyhow!("Uint8Array detached"))?;
            return Ok(bytes.to_vec());
        }
    }
    if let Some(s) = v.as_string() {
        let raw = s.to_string()?;
        // File path heuristic: contains a `/` and exists on disk.
        if (raw.contains('/') || raw.contains('\\')) && std::path::Path::new(&raw).exists() {
            return std::fs::read(&raw).with_context(|| format!("reading {raw}"));
        }
        let trimmed = raw.trim_start_matches("0x");
        return hex::decode(trimmed)
            .with_context(|| format!("decoding hex `{raw}`"));
    }
    Err(anyhow!(
        "expected a Uint8Array, hex string, or file path"
    ))
}
