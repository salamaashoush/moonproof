#![deny(clippy::all)]

//! Moonproof native-runtime — NAPI-RS bindings for the
//! [`moonproof_runtime_ir`] crate.
//!
//! Exposes the runtime-IR introspection surface: parse a
//! `runtime-ir.json` file (the compact compiler's artefact), inspect
//! the contract metadata, circuit signatures, witness signatures,
//! and ledger field info.
//!
//! The dynamic-loading primitive (`deploy_from_ir` /
//! `find_deployed_from_ir`) which drives a live contract pipeline
//! requires a full runtime stack (proof / wallet / midnight / public-
//! data providers). That surface lives in `moonproof_runtime` and
//! has too many cross-concerns to expose cleanly through a node-only
//! NAPI binding right now — hosts that need it should use
//! `crates/ffi-uniffi` (full Tokio runtime + every provider plumbed
//! through callback interfaces).

use moonproof_runtime_ir::{from_json_str, RuntimeIr};
use napi::bindgen_prelude::*;
use napi_derive::napi;

// ============================================================================
// RuntimeIrHandle — typed introspection over runtime-ir.json
// ============================================================================

/// Parsed handle over a Compact compiler `runtime-ir.json` file.
/// Provides typed accessors for the contract's metadata, named
/// circuits, witnesses, and ledger fields.
#[napi]
pub struct RuntimeIrHandle {
    inner: RuntimeIr,
}

#[napi]
impl RuntimeIrHandle {
    /// Load a `runtime-ir.json` from a UTF-8 file path. The file's
    /// contents are parsed up-front; subsequent accessors don't hit
    /// the disk.
    #[napi(factory)]
    pub fn from_path(path: String) -> Result<Self> {
        let json = std::fs::read_to_string(&path)
            .map_err(|e| Error::from_reason(format!("read {path}: {e}")))?;
        Self::from_json(json)
    }

    /// Parse a `runtime-ir.json` from an in-memory JSON string.
    #[napi(factory)]
    pub fn from_json(json: String) -> Result<Self> {
        let inner = from_json_str(&json).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Compiler version stamped into the IR. Useful for sanity-
    /// checking before wiring the IR into a deploy.
    #[napi]
    pub fn compiler_version(&self) -> String {
        self.inner.compiler_version.clone()
    }

    /// Schema version of the runtime-ir JSON.
    #[napi]
    pub fn schema_version(&self) -> u32 {
        self.inner.schema_version
    }

    /// Language version stamped into the IR.
    #[napi]
    pub fn language_version(&self) -> String {
        self.inner.language_version.clone()
    }

    /// Runtime version stamped into the IR.
    #[napi]
    pub fn runtime_version(&self) -> String {
        self.inner.runtime_version.clone()
    }

    /// Names of every circuit declared in the IR.
    #[napi]
    pub fn circuit_names(&self) -> Vec<String> {
        self.inner
            .circuits
            .iter()
            .map(|c| c.name.clone())
            .collect()
    }

    /// Names of every witness declared in the IR.
    #[napi]
    pub fn witness_names(&self) -> Vec<String> {
        self.inner
            .witnesses
            .iter()
            .map(|w| w.name.clone())
            .collect()
    }

    /// Names of every ledger field declared in the IR.
    #[napi]
    pub fn ledger_field_names(&self) -> Vec<String> {
        self.inner.ledger.iter().map(|f| f.name.clone()).collect()
    }

    /// Names of every native function declared in the IR.
    #[napi]
    pub fn native_names(&self) -> Vec<String> {
        self.inner.natives.iter().map(|n| n.name.clone()).collect()
    }
}

// ============================================================================
// Crate-level metadata
// ============================================================================

/// Returns the package version. Useful for wiring assertions in
/// integration tests that pin against a known build.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
