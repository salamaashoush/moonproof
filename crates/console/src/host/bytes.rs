//! `__bytes.*` — host-side cryptographic hash + binary codec helpers
//! (sha256, blake2b, base64). The user-facing `bytes` global is built
//! in the preamble and routes here for the heavy lifting; pure JS
//! handles the trivial conversions (utf8↔Uint8Array, hex which already
//! has its own global).
//!
//! The bridge accepts `Uint8Array | string`; strings are interpreted
//! as UTF-8 unless the user explicitly hex-decodes first via `hex`.

use anyhow::{anyhow, Context as _, Result};
use base64::Engine;
use rquickjs::{Ctx, Function, TypedArray};

use super::{install_namespace, throw};

pub fn install<'js>(ctx: &Ctx<'js>) -> Result<()> {
    let sha256 = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, input: rquickjs::Value<'js>| -> rquickjs::Result<TypedArray<'js, u8>> {
            use sha2::{Digest, Sha256};
            let bytes = match coerce_bytes(&input) {
                Ok(b) => b,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let mut hasher = Sha256::new();
            hasher.update(&bytes);
            let digest: [u8; 32] = hasher.finalize().into();
            TypedArray::new(ctx, digest.as_slice())
        },
    )?;

    let blake2b = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>,
         input: rquickjs::Value<'js>,
         out_bytes: rquickjs::function::Opt<u32>|
         -> rquickjs::Result<TypedArray<'js, u8>> {
            let bytes = match coerce_bytes(&input) {
                Ok(b) => b,
                Err(e) => return Err(throw(&ctx, e)),
            };
            let len = out_bytes.0.unwrap_or(64) as usize;
            if !(1..=64).contains(&len) {
                return Err(throw(&ctx, anyhow!("blake2b output length must be 1..=64 (got {len})")));
            }
            let mut params = blake2b_simd::Params::new();
            params.hash_length(len);
            let digest = params.hash(&bytes);
            TypedArray::new(ctx, digest.as_bytes())
        },
    )?;

    let b64_encode = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, input: rquickjs::Value<'js>| -> rquickjs::Result<String> {
            let bytes = match coerce_bytes(&input) {
                Ok(b) => b,
                Err(e) => return Err(throw(&ctx, e)),
            };
            Ok(base64::engine::general_purpose::STANDARD.encode(&bytes))
        },
    )?;

    let b64_decode = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, input: String| -> rquickjs::Result<TypedArray<'js, u8>> {
            let bytes = match base64::engine::general_purpose::STANDARD.decode(input.as_bytes()) {
                Ok(b) => b,
                Err(e) => return Err(throw(&ctx, anyhow!("base64 decode: {e}"))),
            };
            TypedArray::new(ctx, bytes.as_slice())
        },
    )?;

    install_namespace(
        ctx,
        "__bytes",
        &[
            ("sha256", sha256),
            ("blake2b", blake2b),
            ("base64Encode", b64_encode),
            ("base64Decode", b64_decode),
        ],
    )
    .context("binding __bytes host fns")?;
    Ok(())
}

fn coerce_bytes(v: &rquickjs::Value<'_>) -> Result<Vec<u8>> {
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
        return Ok(raw.into_bytes());
    }
    Err(anyhow!("expected Uint8Array or string"))
}
