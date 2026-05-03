//! `path.*` — pure path-string manipulation host fns.
//!
//! Mirrors a slice of Node's `path` module: `join`, `basename`,
//! `dirname`, `extname`, `resolve`. Operates on the raw string —
//! no filesystem touches happen here.

use anyhow::{Context as _, Result};
use rquickjs::{function::Rest, Ctx, Function};

use super::install_namespace;

pub fn install<'js>(ctx: &Ctx<'js>) -> Result<()> {
    let join = Function::new(ctx.clone(), |segments: Rest<String>| -> rquickjs::Result<String> {
        let mut buf = std::path::PathBuf::new();
        for s in segments.iter() {
            buf.push(s);
        }
        Ok(buf.display().to_string())
    })?;

    let basename = Function::new(ctx.clone(), |path: String| -> rquickjs::Result<String> {
        Ok(std::path::Path::new(&path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_owned())
    })?;

    let dirname = Function::new(ctx.clone(), |path: String| -> rquickjs::Result<String> {
        Ok(std::path::Path::new(&path)
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default())
    })?;

    let extname = Function::new(ctx.clone(), |path: String| -> rquickjs::Result<String> {
        Ok(std::path::Path::new(&path)
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| format!(".{s}"))
            .unwrap_or_default())
    })?;

    let resolve = Function::new(ctx.clone(), |path: String| -> rquickjs::Result<String> {
        let p = std::path::Path::new(&path);
        let abs = if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir().unwrap_or_default().join(p)
        };
        Ok(abs.display().to_string())
    })?;

    install_namespace(
        ctx,
        "path",
        &[
            ("join", join),
            ("basename", basename),
            ("dirname", dirname),
            ("extname", extname),
            ("resolve", resolve),
        ],
    )
    .context("binding path host fns")?;
    Ok(())
}
