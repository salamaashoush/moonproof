#![forbid(unsafe_code)]

//! Native Model Context Protocol (MCP) stdio server and curated Compact
//! agent skills for Midnight smart contract development (`moonproof mcp`
//! and `moonproof agent init`).
//!
//! All tools execute real Moonproof toolchain engines — `compactc --skip-zk`,
//! `moonproof-contracts` static privacy audit (`MP001`–`MP005`) and circuit
//! profiler (`k` / rows / cliff detection), `moonproof-lsp` Tree-sitter CST
//! & workspace indexing, and native `format-compact` / `fixup-compact` —
//! returning compact, structured JSON optimized for LLM context budgets.

pub mod knowledge;
pub mod server;
pub mod tools;

pub use server::serve_stdio;
