//! FFI-facing error type for the runtime-ffi crate.
//!
//! Per RFC 0001's "errors flatten across the FFI boundary" rule, the
//! crate exposes a single shared error variant — every fallible
//! function returns [`RuntimeError::Runtime`] with a context string.
//! The lifecycle SDK (sdk-ffi) carries its own broader error enum;
//! these are intentionally separate per cdylib so the runtime-ffi
//! cdylib stays minimal.

/// Errors raised by `moonproof-runtime-ffi` callbacks. Every variant
/// flattens to `{ details: String }` for cross-binding portability.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum RuntimeError {
    /// Free-form runtime-side error.
    #[error("runtime: {details}")]
    Runtime { details: String },
}

impl RuntimeError {
    pub fn runtime(details: impl Into<String>) -> Self {
        Self::Runtime {
            details: details.into(),
        }
    }
}

impl From<moonproof_runtime::ContractRuntimeError> for RuntimeError {
    fn from(e: moonproof_runtime::ContractRuntimeError) -> Self {
        Self::runtime(e.to_string())
    }
}

impl From<moonproof_runtime::IrDriverError> for RuntimeError {
    fn from(e: moonproof_runtime::IrDriverError) -> Self {
        Self::runtime(e.to_string())
    }
}
