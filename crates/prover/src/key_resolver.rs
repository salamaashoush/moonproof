//! The resolver a proving provider owns.
//!
//! Caller-supplied contract-circuit keys first, then the built-in
//! `ZSwap` / Dust keys. Ledger 9 added `ProvingProvider::resolver`, which
//! hands the resolver back by reference, so a provider has to *own* one
//! rather than build it per call — which also stops us re-creating a
//! [`BuiltinResolver`] (and its two `MidnightDataProvider`s) on every
//! `check` and `prove`.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, OnceLock};

use moonproof_ledger::transient_crypto::proofs::{KeyLocation, ProvingKeyMaterial, Resolver};

use crate::resolver::BuiltinResolver;

/// Contract keys first, built-ins second.
///
/// The built-in half is built on first use: the provider constructors
/// are infallible, while [`BuiltinResolver::new`] can fail, so the
/// error surfaces from `resolve_key` where there is somewhere to put
/// it.
#[derive(Clone, Default)]
pub struct ContractKeyResolver {
    contract_keys: Arc<HashMap<String, ProvingKeyMaterial>>,
    builtin: Arc<OnceLock<BuiltinResolver>>,
}

impl ContractKeyResolver {
    #[must_use]
    pub fn new(contract_keys: Arc<HashMap<String, ProvingKeyMaterial>>) -> Self {
        Self {
            contract_keys,
            builtin: Arc::new(OnceLock::new()),
        }
    }

    /// The caller-supplied key for `key_location`, ignoring built-ins.
    #[must_use]
    pub fn contract_key(&self, key_location: &str) -> Option<ProvingKeyMaterial> {
        self.contract_keys.get(key_location).cloned()
    }

    #[must_use]
    pub fn contract_key_count(&self) -> usize {
        self.contract_keys.len()
    }

    fn builtin(&self) -> io::Result<&BuiltinResolver> {
        if let Some(b) = self.builtin.get() {
            return Ok(b);
        }
        let built = BuiltinResolver::new()?;
        // A concurrent initializer winning the race is fine — both
        // resolve identically.
        let _ = self.builtin.set(built);
        self.builtin
            .get()
            .ok_or_else(|| io::Error::other("builtin resolver init raced to an empty cell"))
    }
}

impl std::fmt::Debug for ContractKeyResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContractKeyResolver")
            .field("contract_key_count", &self.contract_keys.len())
            .field("builtin_initialized", &self.builtin.get().is_some())
            .finish()
    }
}

impl Resolver for ContractKeyResolver {
    async fn resolve_key(&self, key: KeyLocation) -> io::Result<Option<ProvingKeyMaterial>> {
        if let Some(material) = self.contract_keys.get(key.0.as_ref()) {
            return Ok(Some(material.clone()));
        }
        self.builtin()?.resolve_key(key).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_keys_are_consulted_without_touching_the_builtins() {
        let r = ContractKeyResolver::default();
        assert!(r.contract_key("counter/increment").is_none());
        assert_eq!(r.contract_key_count(), 0);
        // Looking up a contract key must not have forced the built-in
        // resolver into existence — that would download SRS metadata.
        assert!(r.builtin.get().is_none());
    }
}
