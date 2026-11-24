//! `__blake2b(input, outBytes?)` behind the preamble's `bytes.blake2b`.
//!
//! BLAKE2b at a caller-chosen digest length (1..=64 bytes) is what
//! Midnight hashes with, and ferrijs's `node:crypto` digests stop at
//! the SHA-2 family, so this one stays native.

use ferrijs::rquickjs::{self, function::Opt, Ctx, Function, TypedArray, Value};

pub fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    ctx.globals()
        .set("__blake2b", Function::new(ctx.clone(), blake2b)?)
}

fn blake2b<'js>(
    ctx: Ctx<'js>,
    input: Value<'js>,
    out_bytes: Opt<u32>,
) -> rquickjs::Result<TypedArray<'js, u8>> {
    let bytes = ferrijs::value::value_to_bytes(&ctx, &input, None)?;
    let len = out_bytes.0.unwrap_or(64) as usize;
    if !(1..=64).contains(&len) {
        return Err(ferrijs::value::range_error(
            &ctx,
            format!("blake2b output length must be 1..=64 (got {len})"),
        ));
    }
    let digest = blake2b_simd::Params::new().hash_length(len).hash(&bytes);
    TypedArray::new(ctx, digest.as_bytes())
}
