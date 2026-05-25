//! Process-static verifier-key cache.
//!
//! The naive sandbox test loads every circuit's verifier key from
//! disk on every test, then attaches it to the contract's
//! `IrExecutable`. The disk read + tagged-deserialize is small but
//! adds up across ~50 tests in a suite. Keys are content-addressed
//! by their parent contract's name so the cache is keyed by
//! `(contract_name)`, populated on first miss, reused for every
//! subsequent deploy of the same contract within the same process.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::RwLock;

use moonproof_contracts::providers::{ZkConfigProvider, ErasedProviders};
use moonproof_contracts::types::{CircuitId, VerifierKey};

/// Map of `circuit_name` → `VerifierKey` for one contract.
type ContractKeys = Arc<HashMap<String, VerifierKey>>;

#[derive(Default)]
struct CacheInner {
    by_contract: HashMap<&'static str, ContractKeys>,
}

/// Process-static key cache. Cheap to clone — internal state is
/// behind an `Arc<RwLock<...>>`.
#[derive(Clone, Default)]
pub(crate) struct VerifierKeyCache {
    inner: Arc<RwLock<CacheInner>>,
}

impl VerifierKeyCache {
    /// Get the cached keys for `contract_name`, populating from
    /// `providers.zk_config` on a miss. Returns an `Arc` so concurrent
    /// readers don't fight on the lock when the keys are warm.
    pub async fn get_or_load(
        &self,
        contract_name: &'static str,
        provable_circuits: &'static [&'static str],
        providers: &Arc<ErasedProviders>,
    ) -> crate::error::Result<ContractKeys> {
        if let Some(keys) = self.inner.read().by_contract.get(contract_name).cloned() {
            return Ok(keys);
        }

        let mut keys = HashMap::with_capacity(provable_circuits.len());
        for name in provable_circuits {
            let id = CircuitId::new((*name).to_owned());
            let vk = providers
                .zk_config
                .get_verifier_key(&id)
                .await
                .map_err(|e| crate::error::TestError::VerifierKeyLoad {
                    contract: contract_name,
                    circuit: (*name).to_owned(),
                    source: anyhow::Error::msg(e.to_string()),
                })?;
            keys.insert((*name).to_owned(), vk);
        }
        let arc = Arc::new(keys);
        self.inner
            .write()
            .by_contract
            .insert(contract_name, arc.clone());
        Ok(arc)
    }
}
