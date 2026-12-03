//! Loader and type-mapping pipeline for moonproof's contract codegen.
//!
//! Loads `runtime-ir.cbor` via [`moonproof_runtime_ir`], runs a
//! versioned type-mapping table that turns Compact `TypeDescriptor`s
//! into Rust binding strings, attaches a content-addressed manifest of
//! the contract's binary key material, and produces a
//! [`TypedContractIR`] bundle that emitters consume.
//!
//! # Hard-error discipline
//!
//! Any descriptor variant the type table does not yet handle surfaces
//! as [`CodegenError::UnsupportedDescriptor`].  Out-of-range `Uint`
//! literals surface as [`CodegenError::UintOutOfRange`].  Both paths
//! refuse to emit incomplete bindings — silent partial codegen is the
//! exact failure mode this crate exists to prevent.

pub mod convert;
pub mod error;
pub mod ir;
pub mod load;
pub mod lock;
pub mod manifest;
pub mod names;
pub mod types;

pub use convert::{value_conv, ValueConv};
pub use error::{CodegenError, Result};
pub use ir::TypedContractIR;
pub use load::{load_typed_contract_ir, load_typed_contract_ir_from_bytes};
pub mod model;
pub use manifest::{ContentAddressedManifest, ManifestEntry};
pub use model::{BindingModel, CircuitModel, ConstructorModel, ContractMeta, PayloadShape};
pub use names::{
    is_ascii_ident, is_js_ident, to_camel, to_pascal, to_snake, validate_binding_names, verbatim,
    HandleSiblingStyle, LangNameProfile, NameRegistry,
};
pub use types::{
    host_leaves, safe_ident, BindingKind, HostLeafTable, NominalDecl, NominalField, Resolver,
    RustBinding, TypesTable, UintRung,
};
