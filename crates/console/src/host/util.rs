//! The console's small helpers, native: `hex`, `bytes`, `time`, `until`,
//! `assert` and `assertEq`, and the REPL's value formatter.

use std::time::{Duration, Instant};

use anyhow::anyhow;
use base64::Engine as _;
use ferrijs::rquickjs::function::Opt;
use ferrijs::rquickjs::{self, CatchResultExt as _, Ctx, Function, Object, Promise, TypedArray, Value};
use sha2::{Digest, Sha256};

use super::throw;

/// Install the helpers as globals.
pub(crate) fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    globals.set("hex", hex_namespace(ctx)?)?;
    globals.set("bytes", bytes_namespace(ctx)?)?;
    globals.set("time", time_namespace(ctx)?)?;
    globals.set("until", Function::new(ctx.clone(), until)?.with_name("until")?)?;
    globals.set("assert", Function::new(ctx.clone(), assert)?.with_name("assert")?)?;
    globals.set("assertEq", Function::new(ctx.clone(), assert_eq)?.with_name("assertEq")?)
}

/// The bytes a script hands over: a `Uint8Array`, an array of numbers, or
/// with `strings`, a string as UTF-8.
fn bytes_of<'js>(ctx: &Ctx<'js>, value: &Value<'js>, strings: bool) -> rquickjs::Result<Vec<u8>> {
    if let (true, Some(s)) = (strings, value.as_string()) {
        return Ok(s.to_string()?.into_bytes());
    }
    if TypedArray::<u8>::from_value(value.clone()).is_ok() || value.as_array().is_some() {
        if let Some(array) = value.as_array() {
            return array.iter::<u8>().collect();
        }
        return ferrijs::value::buffer_source_bytes(ctx, value);
    }
    Err(throw(ctx, anyhow!("expected bytes (a Uint8Array or an array of numbers)")))
}

fn byte_array<'js>(ctx: &Ctx<'js>, bytes: &[u8]) -> rquickjs::Result<Value<'js>> {
    Ok(TypedArray::<u8>::new(ctx.clone(), bytes)?.into_value())
}

fn hex_namespace<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
    let ns = Object::new(ctx.clone())?;
    ns.set(
        "encode",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, bytes: Value<'js>| -> rquickjs::Result<String> {
            Ok(hex::encode(bytes_of(&ctx, &bytes, false)?))
        })?,
    )?;
    ns.set(
        "decode",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, text: String| -> rquickjs::Result<Value<'js>> {
            let trimmed = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).unwrap_or(&text);
            let bytes = hex::decode(trimmed).map_err(|e| throw(&ctx, anyhow!("not hex: {e}")))?;
            byte_array(&ctx, &bytes)
        })?,
    )?;
    Ok(ns)
}

fn bytes_namespace<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
    let ns = Object::new(ctx.clone())?;
    ns.set(
        "utf8Encode",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, text: String| byte_array(&ctx, text.as_bytes()))?,
    )?;
    ns.set(
        "utf8Decode",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, bytes: Value<'js>| -> rquickjs::Result<String> {
            String::from_utf8(bytes_of(&ctx, &bytes, false)?).map_err(|e| throw(&ctx, anyhow!("not UTF-8: {e}")))
        })?,
    )?;
    ns.set(
        "sha256",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, input: Value<'js>| {
            byte_array(&ctx, &Sha256::digest(bytes_of(&ctx, &input, true)?))
        })?,
    )?;
    ns.set(
        "base64Encode",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, input: Value<'js>| -> rquickjs::Result<String> {
            Ok(base64::engine::general_purpose::STANDARD.encode(bytes_of(&ctx, &input, true)?))
        })?,
    )?;
    ns.set(
        "base64Decode",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, text: String| {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(text.trim())
                .map_err(|e| throw(&ctx, anyhow!("not base64: {e}")))?;
            byte_array(&ctx, &bytes)
        })?,
    )?;
    Ok(ns)
}

fn time_namespace<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<Object<'js>> {
    let ns = Object::new(ctx.clone())?;
    ns.set(
        "now",
        Function::new(ctx.clone(), || -> f64 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
        })?,
    )?;
    ns.set(
        "sleep",
        Function::new(ctx.clone(), |ctx: Ctx<'js>, ms: f64| -> rquickjs::Result<Promise<'js>> {
            let wait = duration_ms(&ctx, ms)?;
            super::promise(
                &ctx,
                async move {
                    tokio::time::sleep(wait).await;
                    Ok(())
                },
                |ctx, ()| Ok(Value::new_undefined(ctx.clone())),
            )
        })?,
    )?;
    Ok(ns)
}

fn duration_ms(ctx: &Ctx<'_>, ms: f64) -> rquickjs::Result<Duration> {
    Duration::try_from_secs_f64(ms / 1000.0).map_err(|e| throw(ctx, anyhow!("{ms} ms is not a duration: {e}")))
}

/// `until(predicate, { intervalMs = 250, timeoutMs = 30000 })`: resolves
/// with the first truthy answer of `predicate` (sync or async), checked
/// once before the first wait; rejects on timeout or when the predicate
/// throws.
fn until<'js>(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'js>,
    predicate: Function<'js>,
    options: Opt<Object<'js>>,
) -> rquickjs::Result<Promise<'js>> {
    let options = options.0;
    let option = |key: &str, default: f64| -> rquickjs::Result<f64> {
        match &options {
            Some(obj) => Ok(obj.get::<_, Option<f64>>(key)?.unwrap_or(default)),
            None => Ok(default),
        }
    };
    let interval = duration_ms(&ctx, option("intervalMs", 250.0)?)?;
    let timeout_ms = option("timeoutMs", 30_000.0)?;
    let timeout = duration_ms(&ctx, timeout_ms)?;
    let check_ctx = ctx.clone();
    let work = async move {
        let deadline = Instant::now() + timeout;
        loop {
            let answer: Value = predicate.call(()).catch(&check_ctx).map_err(|e| anyhow!("{e}"))?;
            let answer = match answer.as_promise() {
                Some(pending) => pending.clone().into_future::<Value>().await.catch(&check_ctx).map_err(|e| anyhow!("{e}"))?,
                None => answer,
            };
            if truthy(&answer) {
                return Ok(answer);
            }
            if Instant::now() >= deadline {
                return Err(anyhow!("until() timed out after {timeout_ms}ms"));
            }
            tokio::time::sleep(interval).await;
        }
    };
    super::promise(&ctx, work, |_, answer| Ok(answer))
}

fn truthy(value: &Value<'_>) -> bool {
    if let Some(b) = value.as_bool() {
        return b;
    }
    if let Some(n) = value.as_number() {
        return n != 0.0 && !n.is_nan();
    }
    if let Some(s) = value.as_string() {
        return s.to_string().is_ok_and(|s| !s.is_empty());
    }
    !(value.is_null() || value.is_undefined())
}

/// `assert(condition, message?)`: throws when `condition` is falsy.
fn assert<'js>(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'js>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
    )]
    condition: Value<'js>,
    message: Opt<String>,
) -> rquickjs::Result<()> {
    if truthy(&condition) {
        return Ok(());
    }
    let detail = message.0.map_or_else(String::new, |m| format!(": {m}"));
    Err(throw(&ctx, anyhow!("assertion failed{detail}")))
}

/// `assertEq(actual, expected, message?)`: throws unless the two are the
/// same value (`Object.is`; bigints by value).
fn assert_eq<'js>(
    #[expect(clippy::needless_pass_by_value, reason = "rquickjs hands a native function its `Ctx` by value")]
    ctx: Ctx<'js>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
    )]
    actual: Value<'js>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "rquickjs extracts JS arguments by value; a `&T` parameter would mean a borrowed class instance"
    )]
    expected: Value<'js>,
    message: Opt<String>,
) -> rquickjs::Result<()> {
    let object: Object = ctx.globals().get("Object")?;
    let is: Function = object.get("is")?;
    if is.call::<_, bool>((actual.clone(), expected.clone()))? {
        return Ok(());
    }
    let detail = message.0.map_or_else(String::new, |m| format!(" ({m})"));
    Err(throw(
        &ctx,
        anyhow!("assertEq failed{detail}: {} !== {}", format_value(&ctx, &actual)?, format_value(&ctx, &expected)?),
    ))
}

/// `value` as the REPL shows it: strings quoted, bigints with `n`, arrays
/// and objects one line, a pending promise named as one.
pub(crate) fn format_value<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> rquickjs::Result<String> {
    if value.is_null() {
        return Ok("null".to_owned());
    }
    if value.is_undefined() {
        return Ok("undefined".to_owned());
    }
    if let Some(s) = value.as_string() {
        return Ok(serde_json::to_string(&s.to_string()?).unwrap_or_default());
    }
    if let Some(b) = value.as_bool() {
        return Ok(b.to_string());
    }
    if value.is_number() {
        return ctx.globals().get::<_, Function>("String")?.call((value.clone(),));
    }
    if value.is_big_int() {
        let text: String = ctx.globals().get::<_, Function>("String")?.call((value.clone(),))?;
        return Ok(format!("{text}n"));
    }
    if let Some(function) = value.as_function() {
        let name: Option<String> = function.get("name").ok().filter(|n: &String| !n.is_empty());
        return Ok(format!("[Function: {}]", name.as_deref().unwrap_or("(anonymous)")));
    }
    if let Some(array) = value.as_array() {
        let items = array
            .iter::<Value>()
            .map(|item| format_value(ctx, &item?))
            .collect::<rquickjs::Result<Vec<_>>>()?;
        return Ok(format!("[ {} ]", items.join(", ")));
    }
    if let Some(exception) = value.as_exception() {
        let name: String = exception.get("name").unwrap_or_else(|_| "Error".to_owned());
        return Ok(format!("{name}: {}", exception.message().unwrap_or_default()));
    }
    if value.is_promise() {
        return Ok("Promise { <pending> }".to_owned());
    }
    if let Some(object) = value.as_object() {
        let replacer = Function::new(ctx.clone(), |ctx: Ctx<'js>, _key: Value<'js>, item: Value<'js>| {
            if item.is_big_int() {
                let text: String = ctx.globals().get::<_, Function>("String")?.call((item,))?;
                return Ok::<_, rquickjs::Error>(rquickjs::String::from_str(ctx, &format!("{text}n"))?.into_value());
            }
            Ok(item)
        })?;
        return Ok(match ctx.json_stringify_replacer(object.clone(), replacer) {
            Ok(Some(text)) => text.to_string()?,
            _ => "[Object]".to_owned(),
        });
    }
    ctx.globals().get::<_, Function>("String")?.call((value.clone(),))
}
