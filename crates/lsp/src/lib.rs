//! Compiler-backed Language Server Protocol (LSP) server for Midnight Compact
//! contracts (`moonproof lsp`).
//!
//! Combines:
//! - Concrete syntax trees via `tree-sitter-compact` (document symbols, folding,
//!   go-to-definition, hover, completions)
//! - Debounced real compiler diagnostics via `compactc --skip-zk --vscode`
//! - Live inline static privacy auditing (`MP001`–`MP005`) via
//!   `moonproof_contracts::audit`
//! - Canonical formatting via native `format-compact`
//! - Circuit cost (`k`/rows/utilization) `CodeLens` & Hover from `.moonproof-profile`

pub mod analysis;
pub mod server;
pub mod syntax;

pub use server::serve_stdio;
