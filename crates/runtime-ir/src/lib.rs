//! Rust consumer for compactc's `contract.mpir`.
//!
//! The runtime IR is a language-agnostic CBOR (RFC 8949) serialization
//! of the post-analysis Compact IR (`Ltypescript`).  This crate parses
//! it into typed Rust structures so consumers can drive contract
//! behaviour without the `@midnight-ntwrk/compact-runtime` JS
//! dependency.
//!
//! The IR schema is specified at `compact/doc/runtime-ir.md` (in the
//! patched compactc fork).  This crate's types mirror the schema 1:1;
//! every CBOR construct the emitter produces has a matching Rust enum
//! variant.

#![allow(clippy::manual_strip)]

pub mod cbor_fast;
pub mod de;
pub mod error;
pub mod ir;
pub mod layout;
pub mod loader;
#[cfg(feature = "present")]
pub mod present;
pub mod ser;
pub mod value;

pub use de::{FromValueError, from_runtime_value};
pub use error::{IrError, Result};
pub use ir::{
    AdtOpInvocation, Argument, CapabilitiesMeta, CapabilityDef, CapabilityKind, CircuitBody,
    CircuitBoundsMeta, CircuitCapUsage, Constructor, DebugInfo, Expression, FieldRole, FieldType,
    FrontendLanguage, FrontendMeta, GovernanceSpec, LedgerField, MoonIr, Native, PathElement,
    PrivacyClass, PrivacyMeta, SemanticTypeRole, SourceSpan, Statement, TypeDescriptor, VmInstr,
    VmOp, Witness, WorkflowMeta, WorkflowStepMeta, canonical_intrinsic_name,
};
pub use layout::{AtomLayout, ChunkOrder, FieldLayout, ForeignFieldSplit};
pub use loader::{
    MIN_SCHEMA_VERSION, MOON_IR_FILENAME, SUPPORTED_SCHEMA_VERSION, from_cbor_slice, from_path,
    to_cbor_vec, write_cbor,
};
pub use ser::{ToValueError, to_runtime_value};
pub use value::RuntimeValue;
