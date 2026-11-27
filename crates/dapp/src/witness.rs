//! Declarative witness builders so Rust dapps don't have to hand-write
//! repetitive `impl Witnesses` boilerplate for every contract.

use std::collections::HashMap;
use std::sync::Arc;

use moonproof_runtime::witnesses::{WitnessResult, Witnesses};
use moonproof_runtime::{IrDriverError, IrResult};
use moonproof_runtime_ir::RuntimeValue;

use crate::crypto::CompactMerklePath;

type WitnessHandler =
    Arc<dyn Fn(&RuntimeValue, &RuntimeValue) -> IrResult<WitnessResult> + Send + Sync>;

/// A [`Witnesses`] implementation that rejects every invocation.
/// Useful for contracts without witnesses.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoWitnesses;

impl Witnesses for NoWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        _args: &RuntimeValue,
        _private_state: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        Err(IrDriverError::Witness(format!(
            "no witnesses registered; unexpected call for `{witness_name}`"
        )))
    }
}

/// Object-safe wrapper around `Arc<dyn Witnesses>` implementing [`Witnesses`],
/// allowing dynamic witness providers to be passed into typed `IrExecutable<W>`
/// APIs cleanly.
#[derive(Clone)]
pub struct DynWitnesses(Arc<dyn Witnesses>);

impl std::fmt::Debug for DynWitnesses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynWitnesses").finish_non_exhaustive()
    }
}

impl DynWitnesses {
    /// Wrap any `Arc<dyn Witnesses>`.
    #[must_use]
    pub fn new(inner: Arc<dyn Witnesses>) -> Self {
        Self(inner)
    }

    /// Borrow the underlying `Arc<dyn Witnesses>`.
    #[must_use]
    pub fn as_arc(&self) -> &Arc<dyn Witnesses> {
        &self.0
    }
}

impl Witnesses for DynWitnesses {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        self.0.invoke(witness_name, args, private_state)
    }
}

/// Declarative, cloneable witness dispatcher built from closures.
///
/// ```ignore
/// let witnesses = WitnessMap::new()
///     .bytes("ownerSecretKey", move || *sk.read())
///     .uint_opt("dobValue", move || pending.read().dob_value.map(u64::from))
///     .merkle_path_opt("claimPath", move || pending.read().claim_path.clone());
/// ```
#[derive(Clone, Default)]
pub struct WitnessMap {
    handlers: HashMap<String, WitnessHandler>,
}

impl std::fmt::Debug for WitnessMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut names: Vec<&str> = self.handlers.keys().map(String::as_str).collect();
        names.sort_unstable();
        f.debug_struct("WitnessMap")
            .field("witnesses", &names)
            .finish()
    }
}

impl WitnessMap {
    /// Start an empty witness map.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a stateless witness handler returning a [`RuntimeValue`]
    /// (preserves `private_state` unchanged).
    #[must_use]
    pub fn on<F>(mut self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn(&RuntimeValue) -> Result<RuntimeValue, String> + Send + Sync + 'static,
    {
        self.handlers.insert(
            name.into(),
            Arc::new(move |args, ps| {
                let observed = f(args).map_err(IrDriverError::Witness)?;
                Ok(WitnessResult {
                    observed,
                    next_private_state: ps.clone(),
                })
            }),
        );
        self
    }

    /// Register a stateful witness handler returning `(observed, next_private_state)`.
    #[must_use]
    pub fn stateful<F>(mut self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn(&RuntimeValue, &RuntimeValue) -> Result<(RuntimeValue, RuntimeValue), String>
            + Send
            + Sync
            + 'static,
    {
        self.handlers.insert(
            name.into(),
            Arc::new(move |args, ps| {
                let (observed, next_private_state) = f(args, ps).map_err(IrDriverError::Witness)?;
                Ok(WitnessResult {
                    observed,
                    next_private_state,
                })
            }),
        );
        self
    }

    /// Register a witness returning an optional [`RuntimeValue`].
    #[must_use]
    pub fn value_opt<F>(self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn() -> Option<RuntimeValue> + Send + Sync + 'static,
    {
        let label = name.into();
        let err_label = label.clone();
        self.on(label, move |_| {
            f().ok_or_else(|| format!("witness `{err_label}` has no value staged"))
        })
    }

    /// Register a witness returning fixed-size bytes (e.g. `[u8; 32]`).
    #[must_use]
    pub fn bytes<B, F>(self, name: impl Into<String>, f: F) -> Self
    where
        B: AsRef<[u8]>,
        F: Fn() -> B + Send + Sync + 'static,
    {
        self.on(name, move |_| {
            Ok(RuntimeValue::Bytes(f().as_ref().to_vec()))
        })
    }

    /// Register a witness returning optional bytes (e.g. `Option<[u8; 32]>`).
    #[must_use]
    pub fn bytes_opt<B, F>(self, name: impl Into<String>, f: F) -> Self
    where
        B: AsRef<[u8]>,
        F: Fn() -> Option<B> + Send + Sync + 'static,
    {
        let label = name.into();
        let err_label = label.clone();
        self.on(label, move |_| {
            let b = f().ok_or_else(|| format!("witness `{err_label}` has no bytes staged"))?;
            Ok(RuntimeValue::Bytes(b.as_ref().to_vec()))
        })
    }

    /// Register a witness returning an unsigned integer.
    #[must_use]
    pub fn uint<F>(self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn() -> u64 + Send + Sync + 'static,
    {
        self.on(name, move |_| Ok(RuntimeValue::Int(i128::from(f()))))
    }

    /// Register a witness returning an optional unsigned integer.
    #[must_use]
    pub fn uint_opt<F>(self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn() -> Option<u64> + Send + Sync + 'static,
    {
        let label = name.into();
        let err_label = label.clone();
        self.on(label, move |_| {
            let v = f().ok_or_else(|| format!("witness `{err_label}` has no integer staged"))?;
            Ok(RuntimeValue::Int(i128::from(v)))
        })
    }

    /// Register a witness returning an optional [`CompactMerklePath`].
    #[must_use]
    pub fn merkle_path_opt<F>(self, name: impl Into<String>, f: F) -> Self
    where
        F: Fn() -> Option<CompactMerklePath> + Send + Sync + 'static,
    {
        let label = name.into();
        let err_label = label.clone();
        self.on(label, move |_| {
            let p =
                f().ok_or_else(|| format!("witness `{err_label}` has no Merkle path staged"))?;
            Ok(p.to_runtime_value())
        })
    }

    /// Wrap this witness map in an `Arc<dyn Witnesses>` ready for `Client` calls.
    #[must_use]
    pub fn into_arc(self) -> Arc<dyn Witnesses> {
        Arc::new(self)
    }
}

impl Witnesses for WitnessMap {
    fn invoke(
        &self,
        witness_name: &str,
        args: &RuntimeValue,
        private_state: &RuntimeValue,
    ) -> IrResult<WitnessResult> {
        let handler = self.handlers.get(witness_name).ok_or_else(|| {
            IrDriverError::Witness(format!("unexpected witness `{witness_name}`"))
        })?;
        handler(args, private_state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn witness_map_dispatches_and_preserves_private_state() {
        let map = WitnessMap::new()
            .bytes("ownerSecretKey", || [0x11u8; 32])
            .uint("kycLevel", || 3);

        let ps = RuntimeValue::Int(42);
        let sk = map
            .invoke("ownerSecretKey", &RuntimeValue::Null, &ps)
            .unwrap();
        assert_eq!(sk.observed, RuntimeValue::Bytes(vec![0x11u8; 32]));
        assert_eq!(sk.next_private_state, ps);

        let kyc = map.invoke("kycLevel", &RuntimeValue::Null, &ps).unwrap();
        assert_eq!(kyc.observed, RuntimeValue::Int(3));

        assert!(map.invoke("missing", &RuntimeValue::Null, &ps).is_err());
    }
}
