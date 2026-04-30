//! Emitter error type.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum RustEmitError {
    #[error("codegen-core error: {0}")]
    Core(#[from] moonproof_codegen_core::CodegenError),

    #[error("could not parse {what} '{value}' as a Rust syntax fragment: {source}")]
    Syn {
        what: &'static str,
        value: String,
        #[source]
        source: syn::Error,
    },

    #[error(
        "ledger field '{field}' has unsupported storage shape '{storage}' — \
         the emitter only types Counter-storage fields today"
    )]
    UnsupportedLedgerStorage { field: String, storage: String },
}

pub type Result<T> = std::result::Result<T, RustEmitError>;
