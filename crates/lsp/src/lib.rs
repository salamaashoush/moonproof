//! Compiler-backed Language Server Protocol (LSP) server for Midnight Compact
//! contracts (`moonproof lsp`).
//!
//! Combines:
//! - Exact UTF-16 coordinate mapping ([`line_index`])
//! - Concrete syntax trees via `tree-sitter-compact` ([`syntax`])
//! - Multi-file workspace & prefixed-import indexing ([`workspace`])
//! - Semantic tokens, inlay hints, and ADT/struct/enum dot-completion ([`semantics`])
//! - Quick-fix code actions ([`actions`])
//! - Debounced `compactc --skip-zk --vscode` + live `MP001`–`MP005` static
//!   privacy diagnostics + `.moonproof-profile` cost hints ([`analysis`])
//! - Full `tower-lsp-server` stdio backend ([`server`])

pub mod actions;
pub mod analysis;
pub mod cache;
pub mod line_index;
pub mod semantics;
pub mod server;
pub mod syntax;
pub mod workspace;

pub use server::serve_stdio;
