//! Loader and type-mapping pipeline for moonproof's contract codegen.
//!
//! Loads `runtime-ir.cbor` via [`moonproof_runtime_ir`], runs a
//! versioned type-mapping table that turns Compact `TypeDescriptor`s
//! into Rust binding strings, attaches a content-addressed manifest of
//! the contract's binary key material, and produces a
//! [`TypedContractIR`] bundle that emitters consume.
//!
//! The protocol shape for out-of-process plugins
//! ([`CodeGenRequest`](protocol::CodeGenRequest) /
//! [`CodeGenResponse`](protocol::CodeGenResponse)) is reserved here
//! so non-Rust emitters can adopt the same wire format later — only
//! the in-process Rust path uses it today.
//!
//! # Hard-error discipline
//!
//! Any descriptor variant the type table does not yet handle surfaces
//! as [`CodegenError::UnsupportedDescriptor`].  Out-of-range `Uint`
//! literals surface as [`CodegenError::UintOutOfRange`].  Both paths
//! refuse to emit incomplete bindings — silent partial codegen is the
//! exact failure mode this crate exists to prevent.

pub mod error;
pub mod ir;
pub mod load;
pub mod lock;
pub mod manifest;
pub mod protocol;
pub mod types;

pub use error::{CodegenError, Result};
pub use ir::TypedContractIR;
pub use load::{load_typed_contract_ir, load_typed_contract_ir_from_bytes};
pub use manifest::{ContentAddressedManifest, ManifestEntry};
pub use protocol::{
    CodeGenRequest, CodeGenResponse, GeneratedFile, SerializableTypedContractIR, PROTOCOL_VERSION,
};
pub use types::{
    safe_ident, BindingKind, NominalDecl, NominalField, Resolver, RustBinding, TypesTable,
    UintRung,
};
