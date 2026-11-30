//! `moonproof lsp` — start the compiler-backed Compact Language Server over stdio.

use anyhow::{Context, Result};

use crate::cli::LspArgs;

pub fn run(_args: &LspArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("building tokio runtime for moonproof lsp")?;
    rt.block_on(moonproof_lsp::serve_stdio())
}
