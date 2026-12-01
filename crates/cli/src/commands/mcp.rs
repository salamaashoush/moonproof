//! `moonproof mcp` — start the native Compact Model Context Protocol (MCP)
//! server over stdio.

use anyhow::{Context, Result};

use crate::cli::McpArgs;

pub fn run(args: &McpArgs) -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("building tokio runtime for moonproof mcp")?;
    rt.block_on(moonproof_mcp::serve_stdio(args.workspace.clone()))
}
