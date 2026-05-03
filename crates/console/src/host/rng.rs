//! `rng.*` — deterministic-seed control for the session RNG.
//!
//! In its default mode every host fn that needs randomness (deploy
//! nonces, circuit-call blinding, transfer/faucet/register-dust)
//! samples fresh `OsRng` entropy. Calling `rng.seed(n)` flips the
//! session into seeded mode where every subsequent sub-RNG derives
//! from the same parent seed. Reproducible tx hashes / contract
//! addresses across runs of the same script — the productivity
//! multiplier for fixture builders, regression tests, and bug
//! repros.
//!
//! The keygen / signing paths inside the wallet crate keep using
//! `OsRng` directly and are **not** affected by this seed. Only the
//! console-host RNG sites (transaction-level randomness) are
//! seeded. See the security comment in `crates/console/src/session.rs`.

use anyhow::{anyhow, Context as _, Result};
use rquickjs::{Ctx, Function, TypedArray};

use crate::session::ReplSession;

use super::{install_namespace, throw};

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let seed = {
        let session = session.clone();
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, value: rquickjs::Value<'js>| -> rquickjs::Result<u64> {
                let s = match coerce_u64(&value) {
                    Ok(n) => n,
                    Err(e) => return Err(throw(&ctx, e)),
                };
                session.seed_rng(s);
                Ok(s)
            },
        )?
    };

    let reset = {
        let session = session.clone();
        Function::new(ctx.clone(), move || -> rquickjs::Result<bool> {
            session.reset_rng();
            Ok(true)
        })?
    };

    let seeded = {
        let session = session.clone();
        Function::new(ctx.clone(), move || -> rquickjs::Result<bool> {
            Ok(session.rng_seeded())
        })?
    };

    let bytes = {
        let session = session.clone();
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, n: u32| -> rquickjs::Result<TypedArray<'js, u8>> {
                let buf = session.rng_bytes(n as usize);
                TypedArray::new(ctx, buf.as_slice())
            },
        )?
    };

    install_namespace(
        ctx,
        "rng",
        &[
            ("seed", seed),
            ("reset", reset),
            ("seeded", seeded),
            ("bytes", bytes),
        ],
    )
    .context("binding rng host fns")?;
    Ok(())
}

/// Accept a JS `number`, `bigint`, or decimal-string seed and reduce
/// it to the `u64` `StdRng::seed_from_u64` expects. Wider bigints
/// are reduced modulo 2^64 — explicit truncation, not rejection,
/// matches what most "set seed" UIs do.
fn coerce_u64(v: &rquickjs::Value<'_>) -> Result<u64> {
    use rquickjs::{Coerced, FromJs};
    let coerced = Coerced::<String>::from_js(v.ctx(), v.clone())
        .map_err(|e| anyhow!("coerce seed to string: {e}"))?;
    let raw = coerced.0;
    let trimmed = raw.trim().trim_end_matches('n');
    if let Ok(n) = trimmed.parse::<u64>() {
        return Ok(n);
    }
    if let Ok(big) = trimmed.parse::<i128>() {
        return Ok(big as u64);
    }
    // Last-ditch reduction: `u128::wrapping_truncate` from string.
    if let Ok(big) = trimmed.parse::<u128>() {
        return Ok(big as u64);
    }
    Err(anyhow!("seed `{raw}` is not a numeric / bigint value"))
}
