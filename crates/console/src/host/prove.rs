//! `prove.*` — circuit `k` extraction, SRS prefetch, ZKIR analysis.
//!
//! These mirror the corresponding `moonproof prove {k,fetch-params,
//! circuit-info}` subcommands. The shared [`ProverEngine`] is built
//! once on first use (lazy via the session) so SRS cache lookups
//! don't pay the env-resolution cost on every call.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use anyhow::{anyhow, Context as _, Result};
use ferrijs::rquickjs::{self, Ctx, Function, Promise, TypedArray, Value};
use moonproof_prover::{parse_zkir_tagged, ProverEngine};
use serde::Serialize;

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

pub fn install<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    install_namespace(
        ctx,
        "prove",
        &[
            ("k", Function::new(ctx.clone(), k)?),
            ("fetchParams", Function::new(ctx.clone(), fetch_params)?),
            ("circuitInfo", Function::new(ctx.clone(), circuit_info)?),
            ("preimage", Function::new(ctx.clone(), preimage)?),
            ("tx", Function::new(ctx.clone(), prove_tx)?),
            ("check", Function::new(ctx.clone(), check)?),
        ],
    )
}

fn k<'js>(ctx: Ctx<'js>, ir_input: Value<'js>) -> rquickjs::Result<u32> {
    let bytes = value_to_bytes(&ctx, &ir_input)?;
    let ir = parse_zkir_tagged(&bytes[..])
        .map_err(|e| throw(&ctx, anyhow!("parse_zkir_tagged: {e}")))?;
    Ok(u32::from(ir.k()))
}

fn fetch_params(ctx: Ctx<'_>, k: u32) -> rquickjs::Result<Promise<'_>> {
    let k_u8 = u8::try_from(k).map_err(|_| throw(&ctx, anyhow!("k must fit in u8 (got {k})")))?;
    super::promise(
        &ctx,
        async move {
            shared_engine()?
                .fetch_srs(k_u8)
                .await
                .map_err(|e| anyhow!("fetch_srs k={k_u8}: {e}"))
        },
        |ctx, ()| Ok(Value::new_bool(ctx.clone(), true)),
    )
}

#[derive(Serialize)]
struct CircuitInfo {
    k: u32,
    version: String,
}

fn circuit_info<'js>(ctx: Ctx<'js>, json: String) -> rquickjs::Result<Value<'js>> {
    let ir = ProverEngine::parse_zkir(&json)
        .map_err(|e| throw(&ctx, anyhow!("parse_zkir JSON: {e}")))?;
    let info = CircuitInfo {
        k: u32::from(ProverEngine::circuit_k(&ir)),
        version: format!("v{}", ir.major()),
    };
    super::to_js(&ctx, &info)
}

fn preimage<'js>(ctx: Ctx<'js>, input: Value<'js>) -> rquickjs::Result<Promise<'js>> {
    let bytes = value_to_bytes(&ctx, &input)?;
    super::promise(
        &ctx,
        async move {
            shared_engine()?
                .prove_serialized_preimage(&bytes)
                .await
                .map_err(|e| anyhow!("prove preimage: {e}"))
        },
        |ctx, proof: Vec<u8>| Ok(TypedArray::new(ctx.clone(), proof.as_slice())?.into_value()),
    )
}

fn prove_tx<'js>(ctx: Ctx<'js>, input: Value<'js>) -> rquickjs::Result<Promise<'js>> {
    let bytes = value_to_bytes(&ctx, &input)?;
    super::promise(
        &ctx,
        async move {
            shared_engine()?
                .prove_tx_bytes(&bytes)
                .await
                .map_err(|e| anyhow!("prove tx: {e}"))
        },
        |ctx, proven: Vec<u8>| Ok(TypedArray::new(ctx.clone(), proven.as_slice())?.into_value()),
    )
}

fn check<'js>(ctx: Ctx<'js>, input: Value<'js>) -> rquickjs::Result<Promise<'js>> {
    let bytes = value_to_bytes(&ctx, &input)?;
    super::promise(
        &ctx,
        async move {
            shared_engine()?
                .check_serialized_preimage(&bytes)
                .await
                .map_err(|e| anyhow!("check preimage: {e}"))
        },
        |ctx, inputs| super::to_js(ctx, &inputs),
    )
}

/// Coerce a JS value to a byte buffer. Accepts any byte-shaped value
/// (`Uint8Array`, `Buffer`, `ArrayBuffer`), a hex string (with or
/// without `0x` prefix), or a path-shaped string naming a file, which
/// is read under the realm's `read` grant.
pub(super) fn value_to_bytes<'js>(ctx: &Ctx<'js>, v: &Value<'js>) -> rquickjs::Result<Vec<u8>> {
    if let Some(s) = v.as_string() {
        let raw = s.to_string()?;
        // File path heuristic: contains a `/` and exists on disk.
        let path = Path::new(&raw);
        if (raw.contains('/') || raw.contains('\\')) && path.exists() {
            ferrijs::std::permissions::check_read(ctx, path)?;
            return std::fs::read(path)
                .with_context(|| format!("reading {raw}"))
                .map_err(|e| throw(ctx, e));
        }
        let trimmed = raw.trim_start_matches("0x");
        return hex::decode(trimmed)
            .with_context(|| format!("decoding hex `{raw}`"))
            .map_err(|e| throw(ctx, e));
    }
    if v.is_object() {
        return ferrijs::value::buffer_source_bytes(ctx, v);
    }
    Err(throw(
        ctx,
        anyhow!("expected a Uint8Array, hex string, or file path"),
    ))
}
