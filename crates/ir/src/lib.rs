//! `MoonIr`: the Compact contract IR moonproof executes.
//!
//! The lifter (`moonproof-compact-lift`) produces it from the official
//! compactc's output; `MoonVM` (`moonproof-vm`) executes it; it is stored
//! as `contract.mpir`, a language-agnostic CBOR (RFC 8949) encoding of
//! the [`ir`] types, so consumers can drive a contract without the
//! `@midnight-ntwrk/compact-runtime` JS dependency.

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

/// The local an `emit` binds its evaluated payload to while its VM ops
/// run; the ops read the payload through a reference to it.
pub const EMIT_PAYLOAD_VAR: &str = "__emit_payload";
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
    MOON_IR_FILENAME, SCHEMA_VERSION, from_cbor_slice, from_path, to_cbor_vec, write_cbor,
};
pub use ser::{ToValueError, to_runtime_value};
pub use value::RuntimeValue;
