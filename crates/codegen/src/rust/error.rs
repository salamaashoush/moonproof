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
         expected Counter / Cell / Map / Set / List / MerkleTree / HistoricMerkleTree"
    )]
    UnsupportedLedgerStorage { field: String, storage: String },

    #[error(
        "atom-walker hit a descriptor variant `{variant}` it does not handle — \
         storage shapes (Map, Set, List, MerkleTree, …) only legal at the top \
         of a ledger field, not nested inside a Cell descriptor"
    )]
    UnsupportedDescriptorInWalk { variant: &'static str },
}

pub type Result<T> = std::result::Result<T, RustEmitError>;
