//! Host-supplied witness dispatcher.
//!
//! Hosts implement [`Witnesses`] in their host language; codegen-emitted
//! `Contract` classes wrap the host's per-contract witness map into an
//! instance of this trait and pass it to [`crate::ir_executable::IrExecutable`]
//! and to the SDK-side lifecycle entry points (`compile_contract`).
//!
//! Cross-cdylib re-export: the SDK-side cdylib (`crates/ffi-uniffi`)
//! re-uses the same trait via [`uniffi::use_remote_type!`] so a single
//! host-language `Witnesses` class binds against both modules. See
//! `crates/ffi-uniffi/src/witnesses.rs` for the consumer side.

use std::sync::Arc;

use moonproof_runtime::witnesses::{WitnessResult, Witnesses as DriverWitnesses};
use moonproof_runtime::{IrDriverError, IrResult};
use moonproof_runtime_ir::RuntimeValue;

use crate::error::RuntimeFfiError;
use crate::runtime_value::{ffi_to_runtime_value, FfiRuntimeValue};

/// Result of one witness invocation. The `observed` value is what the
/// circuit reads; `next_private_state` is the rotated private state
/// the host wants persisted for follow-up calls.
#[derive(Clone, uniffi::Record)]
pub struct WitnessInvocation {
    pub observed: FfiRuntimeValue,
    pub next_private_state: FfiRuntimeValue,
}

/// Host-side witness dispatcher.
///
/// `Send + Sync` is load-bearing: the IR driver may invoke witnesses
/// from worker threads. Implementations holding mutable host state
/// must internally synchronise.
#[uniffi::export(callback_interface)]
pub trait Witnesses: Send + Sync {
    /// Invoke `witness_name` with the current `private_state` +
    /// circuit-supplied `args`. Both arrive as typed
    /// [`FfiRuntimeValue`]; the host returns the observed value plus
    /// the rotated private state in the same shape.
    fn invoke(
        &self,
        witness_name: String,
        args: FfiRuntimeValue,
        private_state: FfiRuntimeValue,
    ) -> Result<WitnessInvocation, RuntimeFfiError>;
}

/// Adapter from the FFI [`Witnesses`] callback to
/// [`moonproof_runtime::witnesses::Witnesses`]. Crate-pub so
/// [`crate::ir_executable::IrExecutable`] can construct the
/// `IrExecutable<WitnessesAdapter>` it stores.
pub struct WitnessesAdapter {
    inner: Arc<dyn Witnesses>,
}

impl WitnessesAdapter {
    pub fn new(inner: Arc<dyn Witnesses>) -> Self {
        Self { inner }
    }

    pub fn from_box(inner: Box<dyn Witnesses>) -> Self {
        Self { inner: inner.into() }
    }
}

impl std::fmt::Debug for WitnessesAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WitnessesAdapter").finish_non_exhaustive()
    }
}

impl DriverWitnesses for WitnessesAdapter {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        let result = self
            .inner
            .invoke(
                witness_name.to_owned(),
                args.clone().into(),
                private_state.clone().into(),
            )
            .map_err(|e| IrDriverError::Witness(format!("{e}")))?;
        let observed = ffi_to_runtime_value(result.observed)
            .map_err(|e| IrDriverError::Witness(format!("observed decode: {e}")))?;
        let next_private_state = ffi_to_runtime_value(result.next_private_state)
            .map_err(|e| IrDriverError::Witness(format!("next_private_state decode: {e}")))?;
        Ok(WitnessResult {
            observed,
            next_private_state,
        })
    }
}
