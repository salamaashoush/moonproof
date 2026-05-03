//! `process.*` — script-runtime introspection.
//!
//! Mirrors a subset of Node's `process` global so a script invoked via
//! `moonproof console --exec foo.js -- --flag arg` can read its CLI
//! arguments, environment variables, and trigger an explicit exit.
//!
//! Only the surface scripts actually need is exposed:
//! `argv` (script path + trailing args), `env(name)` (single-key
//! lookup, no full env dump), `exit(code)` (immediate process exit).

use anyhow::{Context as _, Result};
use rquickjs::{Array, Ctx, Function, Object};

use crate::session::ReplSession;

pub fn install<'js>(ctx: &Ctx<'js>, session: ReplSession) -> Result<()> {
    let process = Object::new(ctx.clone()).context("constructing process object")?;

    let argv = Array::new(ctx.clone())?;
    let mut idx = 0;
    if let Some(exec) = session.exec_path() {
        argv.set(idx, exec.display().to_string())?;
        idx += 1;
    }
    for arg in session.script_args() {
        argv.set(idx, arg.clone())?;
        idx += 1;
    }
    process.set("argv", argv)?;

    let env = Function::new(
        ctx.clone(),
        |_ctx: Ctx<'js>, name: String| -> rquickjs::Result<rquickjs::Value<'js>> {
            match std::env::var(&name) {
                Ok(v) => {
                    let s = rquickjs::String::from_str(_ctx.clone(), &v)?;
                    Ok(s.into_value())
                }
                Err(_) => Ok(rquickjs::Value::new_undefined(_ctx.clone())),
            }
        },
    )?;
    process.set("env", env)?;

    let exit = Function::new(
        ctx.clone(),
        |_ctx: Ctx<'js>, code: rquickjs::function::Opt<i32>| -> rquickjs::Result<()> {
            std::process::exit(code.0.unwrap_or(0));
        },
    )?;
    process.set("exit", exit)?;

    let cwd = Function::new(ctx.clone(), |ctx: Ctx<'js>| -> rquickjs::Result<String> {
        std::env::current_dir()
            .map(|p| p.display().to_string())
            .map_err(|e| super::throw(&ctx, anyhow::anyhow!("cwd: {e}")))
    })?;
    process.set("cwd", cwd)?;

    ctx.globals()
        .set("process", process)
        .context("binding process global")?;
    Ok(())
}
