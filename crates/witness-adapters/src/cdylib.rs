//! `dlopen`'d cdylib witness backend.
//!
//! Library must export a single C-ABI symbol:
//!
//! ```text
//! extern "C" fn moonproof_witness(
//!     name: *const u8, name_len: usize,
//!     args_json: *const u8, args_len: usize,
//!     ps_json: *const u8, ps_len: usize,
//!     out: *mut u8, out_cap: usize,
//! ) -> u32;
//! ```
//!
//! Contract:
//!
//! - The host writes a JSON request `{ "observed": …,
//!   "next_private_state": … }` (or `{ "error": "…" }`) into
//!   `out[..out_cap]` and returns the number of bytes written.
//! - Returning `0` is interpreted as "buffer too small or no
//!   response written"; the host doubles `out_cap` and retries up to
//!   3 times.
//! - Returning > `out_cap` is interpreted as "needed N bytes" — the
//!   host re-allocates and retries with the requested capacity.

use std::path::PathBuf;
use std::sync::Mutex;

use libloading::{Library, Symbol};
use moonproof_runtime::ir::error::{IrDriverError, Result};
use moonproof_runtime::ir::witnesses::{WitnessResult, Witnesses};
use serde_json::Value;

#[derive(Debug, thiserror::Error)]
pub enum CdylibWitnessError {
    #[error("dlopen `{0}` failed: {1}")]
    Open(PathBuf, libloading::Error),
    #[error("missing `moonproof_witness` symbol in `{0}`: {1}")]
    MissingSymbol(PathBuf, libloading::Error),
}

type WitnessFn = unsafe extern "C" fn(
    name: *const u8,
    name_len: usize,
    args: *const u8,
    args_len: usize,
    ps: *const u8,
    ps_len: usize,
    out: *mut u8,
    out_cap: usize,
) -> u32;

/// Witness backend backed by a `dlopen`'d cdylib that exports
/// `moonproof_witness`.
pub struct CdylibWitnesses {
    inner: Mutex<Inner>,
    path: PathBuf,
}

struct Inner {
    // The library must outlive the symbol; keep both behind the
    // mutex.  `Library` doesn't expose `Send + Sync`, so the mutex
    // doubles as our serialization point.
    _lib: Library,
    function: WitnessFn,
}

impl std::fmt::Debug for CdylibWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CdylibWitnesses")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl CdylibWitnesses {
    /// `dlopen` the cdylib at `path` and resolve the
    /// `moonproof_witness` symbol.
    pub fn open(path: impl Into<PathBuf>) -> std::result::Result<Self, CdylibWitnessError> {
        let path = path.into();
        // SAFETY: `Library::new` is unsafe because dlopen runs the
        // dylib's static initializers.  The host accepts that risk by
        // passing the cdylib path explicitly.
        let lib = unsafe { Library::new(&path) }
            .map_err(|e| CdylibWitnessError::Open(path.clone(), e))?;
        // SAFETY: `Library::get` returns a typed `Symbol<F>` that
        // shares the lib's lifetime; we copy the function pointer
        // out and stash the library next to it so the pointer stays
        // valid.
        let symbol: Symbol<WitnessFn> = unsafe { lib.get(b"moonproof_witness\0") }
            .map_err(|e| CdylibWitnessError::MissingSymbol(path.clone(), e))?;
        let function = *symbol;
        Ok(Self {
            inner: Mutex::new(Inner {
                _lib: lib,
                function,
            }),
            path,
        })
    }
}

impl Witnesses for CdylibWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &Value,
        private_state: &Value,
    ) -> Result<WitnessResult> {
        let inner = self
            .inner
            .lock()
            .map_err(|_| IrDriverError::Witness("cdylib witness mutex poisoned".into()))?;
        let args_bytes = serde_json::to_vec(args)
            .map_err(|e| IrDriverError::Witness(format!("encoding witness args: {e}")))?;
        let ps_bytes = serde_json::to_vec(private_state)
            .map_err(|e| IrDriverError::Witness(format!("encoding private state: {e}")))?;
        let name_bytes = witness_name.as_bytes();

        let mut cap = 4096usize;
        let mut buf = vec![0u8; cap];
        for _ in 0..4 {
            // SAFETY: All four (ptr, len) pairs come from live `Vec`/
            // `&str` borrows held for the duration of the call.  The
            // cdylib must not retain pointers past return.
            let n = unsafe {
                (inner.function)(
                    name_bytes.as_ptr(),
                    name_bytes.len(),
                    args_bytes.as_ptr(),
                    args_bytes.len(),
                    ps_bytes.as_ptr(),
                    ps_bytes.len(),
                    buf.as_mut_ptr(),
                    cap,
                )
            };
            let n = n as usize;
            if n == 0 {
                cap *= 2;
                buf.resize(cap, 0);
                continue;
            }
            if n > cap {
                cap = n;
                buf.resize(cap, 0);
                continue;
            }
            let response: Value = serde_json::from_slice(&buf[..n]).map_err(|e| {
                IrDriverError::Witness(format!(
                    "parsing cdylib witness response: {e} (raw: {:?})",
                    &buf[..n]
                ))
            })?;
            if let Some(err) = response.get("error").and_then(|v| v.as_str()) {
                return Err(IrDriverError::Witness(format!(
                    "cdylib witness reported error for `{witness_name}`: {err}"
                )));
            }
            let observed = response.get("observed").cloned().ok_or_else(|| {
                IrDriverError::Witness(format!(
                    "cdylib witness response missing `observed` for `{witness_name}`"
                ))
            })?;
            let next_private_state =
                response.get("next_private_state").cloned().ok_or_else(|| {
                    IrDriverError::Witness(format!(
                        "cdylib witness response missing `next_private_state` for `{witness_name}`"
                    ))
                })?;
            return Ok(WitnessResult {
                observed,
                next_private_state,
            });
        }
        Err(IrDriverError::Witness(format!(
            "cdylib witness `{witness_name}` never produced a response after 4 buffer doublings"
        )))
    }
}
