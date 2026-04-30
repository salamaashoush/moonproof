//! Protocol shape for Stage 2 — the per-language emitter envelope.
//!
//! Stage 2 today is a single in-process Rust emitter (the
//! `moonproof-codegen-rust` crate).  The protocol is reserved here so
//! out-of-process plugins (TS / Python / Kotlin / ...) can adopt the
//! same wire shape later without touching the core's call sites.
//!
//! Per RFC 0004 §"Plugin protocol", this is the protoc-style
//! `CodeGenRequest` / `CodeGenResponse` pair, JSON-encoded.  The
//! `runtime_ir` round-trips via `serde_json` so the request stays
//! plain JSON over a pipe.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ir::TypedContractIR;
use crate::manifest::ContentAddressedManifest;

/// Codegen-core schema-version reported in every request.  Plugins
/// reject incompatible major versions.
pub const PROTOCOL_VERSION: u32 = 1;

/// Wire envelope for one contract's Stage-2 invocation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeGenRequest {
    /// Codegen-core protocol version.  Plugins compare against
    /// [`PROTOCOL_VERSION`] and refuse unknown majors.
    pub protocol_version: u32,
    /// Caller-supplied semver of the moonproof binary, for
    /// diagnostics.  Plugins log + reject incompatible cores.
    pub moonproof_codegen_version: String,
    /// The typed IR bundle to emit against.
    pub contract: SerializableTypedContractIR,
    /// Per-language options.  Free-form JSON so plugins can declare
    /// their own knobs without protocol churn.
    #[serde(default)]
    pub options: serde_json::Value,
}

/// JSON-friendly mirror of [`TypedContractIR`].  The runtime IR is
/// serialized verbatim; descriptor bindings + manifest cross via
/// their derived serde impls.  Reconstituting the typed form on the
/// plugin side is a single `from()` call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializableTypedContractIR {
    pub contract_name: String,
    pub runtime_ir: moonproof_runtime_ir::ir::RuntimeIr,
    pub descriptor_bindings: indexmap::IndexMap<String, SerializableRustBinding>,
    pub manifest: ContentAddressedManifest,
}

/// JSON shape for one descriptor's resolved binding.  Plugins
/// reconstitute [`crate::types::RustBinding`] from this without
/// needing access to the live `Resolver` instance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializableRustBinding {
    pub rendered: String,
    pub kind: SerializableBindingKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "k")]
pub enum SerializableBindingKind {
    Primitive,
    Array,
    Tuple,
    Unit,
    Struct(SerializableNominalDecl),
    Enum(SerializableNominalDecl),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializableNominalDecl {
    pub ir_name: String,
    pub canonical_name: String,
    #[serde(default)]
    pub fields: Vec<SerializableNominalField>,
    #[serde(default)]
    pub enum_variants: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SerializableNominalField {
    pub name: String,
    pub binding: SerializableRustBinding,
}

// ===========================================================================
// Conversions — typed <-> serializable
// ===========================================================================

impl From<&TypedContractIR> for SerializableTypedContractIR {
    fn from(t: &TypedContractIR) -> Self {
        Self {
            contract_name: t.contract_name.clone(),
            runtime_ir: (*t.runtime_ir).clone(),
            descriptor_bindings: t
                .descriptor_bindings
                .iter()
                .map(|(k, v)| (k.clone(), v.into()))
                .collect(),
            manifest: t.manifest.clone(),
        }
    }
}

impl From<SerializableTypedContractIR> for TypedContractIR {
    fn from(s: SerializableTypedContractIR) -> Self {
        Self {
            contract_name: s.contract_name,
            runtime_ir: Arc::new(s.runtime_ir),
            descriptor_bindings: s
                .descriptor_bindings
                .into_iter()
                .map(|(k, v)| (k, v.into()))
                .collect(),
            manifest: s.manifest,
        }
    }
}

impl From<&crate::types::RustBinding> for SerializableRustBinding {
    fn from(b: &crate::types::RustBinding) -> Self {
        SerializableRustBinding {
            rendered: b.rendered.clone(),
            kind: (&b.kind).into(),
        }
    }
}

impl From<SerializableRustBinding> for crate::types::RustBinding {
    fn from(s: SerializableRustBinding) -> Self {
        crate::types::RustBinding {
            rendered: s.rendered,
            kind: s.kind.into(),
        }
    }
}

impl From<&crate::types::BindingKind> for SerializableBindingKind {
    fn from(b: &crate::types::BindingKind) -> Self {
        use crate::types::BindingKind as B;
        match b {
            B::Primitive => Self::Primitive,
            B::Array => Self::Array,
            B::Tuple => Self::Tuple,
            B::Unit => Self::Unit,
            B::Struct(d) => Self::Struct(d.into()),
            B::Enum(d) => Self::Enum(d.into()),
        }
    }
}

impl From<SerializableBindingKind> for crate::types::BindingKind {
    fn from(s: SerializableBindingKind) -> Self {
        use crate::types::BindingKind as B;
        match s {
            SerializableBindingKind::Primitive => B::Primitive,
            SerializableBindingKind::Array => B::Array,
            SerializableBindingKind::Tuple => B::Tuple,
            SerializableBindingKind::Unit => B::Unit,
            SerializableBindingKind::Struct(d) => B::Struct(d.into()),
            SerializableBindingKind::Enum(d) => B::Enum(d.into()),
        }
    }
}

impl From<&crate::types::NominalDecl> for SerializableNominalDecl {
    fn from(d: &crate::types::NominalDecl) -> Self {
        Self {
            ir_name: d.ir_name.clone(),
            canonical_name: d.canonical_name.clone(),
            fields: d
                .fields
                .iter()
                .map(|f| SerializableNominalField {
                    name: f.name.clone(),
                    binding: (&f.binding).into(),
                })
                .collect(),
            enum_variants: d.enum_variants.clone(),
        }
    }
}

impl From<SerializableNominalDecl> for crate::types::NominalDecl {
    fn from(s: SerializableNominalDecl) -> Self {
        Self {
            ir_name: s.ir_name,
            canonical_name: s.canonical_name,
            fields: s
                .fields
                .into_iter()
                .map(|f| crate::types::NominalField {
                    name: f.name,
                    binding: f.binding.into(),
                })
                .collect(),
            enum_variants: s.enum_variants,
        }
    }
}

/// Wire envelope for a plugin's emitted file set.  Plugins write the
/// JSON to stdout; the core reads, validates, and writes files at
/// the listed paths.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "kebab-case")]
pub enum CodeGenResponse {
    Ok { files: Vec<GeneratedFile> },
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedFile {
    /// Path relative to the caller-supplied `--out` directory.
    pub path: PathBuf,
    /// File contents.  UTF-8 for source files; binary contents are
    /// out of scope for this protocol revision.
    pub contents: String,
    /// Lowercase hex sha256 of `contents` — populated by the core
    /// before writing so the `ir.lock.json` machinery can diff
    /// generated source without re-hashing.
    pub sha256: String,
    /// Free-form per-language metadata.  Empty for the in-process
    /// Rust emitter; non-Rust plugins use this for language-specific
    /// post-processing hooks (lockfile updates etc.).
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{BindingKind, NominalDecl, RustBinding};

    #[test]
    fn binding_round_trips_through_serializable() {
        let b = RustBinding {
            rendered: "Either".into(),
            kind: BindingKind::Struct(NominalDecl {
                ir_name: "Either".into(),
                canonical_name: "Either".into(),
                fields: vec![],
                enum_variants: vec![],
            }),
        };
        let s: SerializableRustBinding = (&b).into();
        let back: RustBinding = s.into();
        assert_eq!(back.rendered, b.rendered);
        assert!(matches!(back.kind, BindingKind::Struct(_)));
    }

    #[test]
    fn protocol_version_is_one() {
        assert_eq!(PROTOCOL_VERSION, 1);
    }
}
