//! Error type for codegen-core.

use std::path::PathBuf;

use thiserror::Error;

/// Details of an identifier collision after target-language case normalization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentifierClashInfo {
    pub contract: String,
    pub lang: &'static str,
    pub scope: &'static str,
    pub emitted: String,
    pub first: String,
    pub second: String,
}

/// Details of a manifest SHA-256 digest mismatch (boxed on [`CodegenError`] so
/// the error enum stays compact on every target).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestDigestMismatchInfo {
    pub circuit: String,
    pub kind: &'static str,
    pub declared: String,
    pub computed: String,
    pub path: PathBuf,
}

#[derive(Debug, Error)]
pub enum CodegenError {
    #[error("io error reading {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("runtime-ir parse error: {0}")]
    Ir(#[from] moonproof_runtime_ir::IrError),

    #[error("types.toml parse error: {0}")]
    TypesToml(#[from] toml::de::Error),

    #[error("manifest.toml parse error at {path}: {source}")]
    Manifest {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },

    #[error(
        "manifest digest mismatch for {}.{}: \
         declared {}, computed {} from {}",
        .0.circuit, .0.kind, .0.declared, .0.computed, .0.path.display()
    )]
    ManifestDigestMismatch(Box<ManifestDigestMismatchInfo>),

    #[error(
        "no Uint binding for maxval {maxval} — Compact's largest \
         fixed-width unsigned is Uint<128>; types.toml ladder ends at u128"
    )]
    UintOutOfRange { maxval: String },

    #[error("type descriptor {variant} is not yet supported by codegen-core")]
    UnsupportedDescriptor { variant: &'static str },

    #[error(
        "Opaque<{ts_type:?}> has no canonical Rust mapping in codegen-core; \
         add a primitive binding under [primitives.opaque] in types.toml or \
         use one of the supported sentinels (\"string\", \"Uint8Array\")"
    )]
    UnsupportedOpaque { ts_type: String },

    #[error(
        "duplicate Struct descriptor name '{name}' with different field \
         shapes (descriptors {first_id} and {second_id}). \
         The second occurrence is mangled with a `_d<id>` suffix; both \
         shapes must be emitted as distinct sibling declarations."
    )]
    StructNameCollision {
        name: String,
        first_id: String,
        second_id: String,
    },

    #[error(
        "manifest is missing entries for circuit '{circuit}' \
         (expected {expected:?})"
    )]
    ManifestMissingCircuit {
        circuit: String,
        expected: &'static [&'static str],
    },

    #[error("contract directory {0} has no readable runtime-ir.cbor")]
    NoRuntimeIr(PathBuf),

    #[error("contract '{from}' depends_on unknown contract '{contract}' (no `[contracts.{contract}]` section in moonproof.toml)")]
    ContractUnknownDependency { from: String, contract: String },

    #[error("contract dependency cycle involving {chain:?}")]
    ContractDependencyCycle { chain: Vec<String> },

    #[error("contract '{contract}' references missing output directory {dir}")]
    ContractMissingOutputDir { contract: String, dir: PathBuf },

    #[error(
        "{} ({} {}): `{}` and `{}` both map to `{}`",
        .0.contract, .0.lang, .0.scope, .0.first, .0.second, .0.emitted
    )]
    IdentifierClash(Box<IdentifierClashInfo>),

    #[error("{contract} ({lang} {scope}): `{raw}` has no valid target identifier")]
    EmptyIdentifier {
        contract: String,
        lang: &'static str,
        scope: &'static str,
        raw: String,
    },

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, CodegenError>;
