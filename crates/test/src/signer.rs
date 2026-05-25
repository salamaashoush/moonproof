//! Test signers — pre-funded named identities for multi-party tests.
//!
//! Mirrors `ink_e2e::alice() / bob() / charlie() / dave() / eve() /
//! ferdie()`. Names are stable across runs so tests are reproducible.
//!
//! In v1 of the harness all signers map to distinct *derivation
//! indices* of the same genesis test wallet seed. The genesis seed
//! pre-funds account index 0 with NIGHT; the harness funds higher
//! indices on first use by submitting transfers from the genesis
//! account. Signers are cheap to clone — they carry an index, not key
//! material.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;

/// A test identity. Cheap to clone — opaque handle into the
/// [`SignerRegistry`].
#[derive(Debug, Clone)]
pub struct Signer {
    inner: Arc<SignerInner>,
}

#[derive(Debug)]
struct SignerInner {
    name: String,
    derivation_index: u32,
}

impl Signer {
    /// Display name (`"alice"`, `"bob"`, …).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.inner.name
    }

    /// HD-wallet derivation index this signer is bound to. Index 0 is
    /// the genesis test wallet (pre-funded on a fresh `undeployed`
    /// chain).
    #[must_use]
    pub fn derivation_index(&self) -> u32 {
        self.inner.derivation_index
    }
}

/// Pre-funded named test identities. The default registry seeds the
/// canonical six (alice → ferdie) at indices 0..=5.
#[derive(Debug, Clone, Default)]
pub struct SignerRegistry {
    inner: Arc<Mutex<RegistryInner>>,
}

#[derive(Debug, Default)]
struct RegistryInner {
    by_name: HashMap<String, Signer>,
    next_index: u32,
}

impl SignerRegistry {
    /// Build with the canonical six pre-funded signers.
    #[must_use]
    pub fn with_defaults() -> Self {
        let reg = Self::default();
        for name in [
            "alice", "bob", "charlie", "dave", "eve", "ferdie",
        ] {
            let _ = reg.register(name);
        }
        reg
    }

    /// Look up a signer by name; auto-registers at the next free index
    /// if the name has not been seen before. Tests that need stable
    /// indices should pre-register via [`Self::register`] in setup.
    pub fn get_or_register(&self, name: impl Into<String>) -> Signer {
        let name = name.into();
        let mut g = self.inner.lock();
        if let Some(s) = g.by_name.get(&name) {
            return s.clone();
        }
        let derivation_index = g.next_index;
        g.next_index = g.next_index.checked_add(1).expect("derivation index overflow");
        let signer = Signer {
            inner: Arc::new(SignerInner {
                name: name.clone(),
                derivation_index,
            }),
        };
        g.by_name.insert(name, signer.clone());
        signer
    }

    /// Pre-register a signer at the next free index. Idempotent —
    /// returns the existing entry if `name` was already registered.
    pub fn register(&self, name: impl Into<String>) -> Signer {
        self.get_or_register(name)
    }

    /// Look up an existing signer; panics if `name` isn't registered.
    /// Use [`Self::get_or_register`] for the auto-register path.
    #[must_use]
    pub fn get(&self, name: &str) -> Signer {
        self.inner
            .lock()
            .by_name
            .get(name)
            .cloned()
            .unwrap_or_else(|| panic!("signer `{name}` not registered"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_register_six_named_signers_at_low_indices() {
        let reg = SignerRegistry::with_defaults();
        assert_eq!(reg.get("alice").derivation_index(), 0);
        assert_eq!(reg.get("ferdie").derivation_index(), 5);
    }

    #[test]
    fn get_or_register_is_idempotent_per_name() {
        let reg = SignerRegistry::default();
        let a = reg.get_or_register("alice");
        let b = reg.get_or_register("alice");
        assert_eq!(a.derivation_index(), b.derivation_index());
    }

    #[test]
    fn fresh_names_take_next_free_index() {
        let reg = SignerRegistry::with_defaults();
        let mallory = reg.get_or_register("mallory");
        assert_eq!(mallory.derivation_index(), 6);
    }
}
