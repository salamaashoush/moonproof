//! Cross-contract call support: the code each callee address runs.
//!
//! A circuit that calls another contract needs that contract's runtime
//! IR and ZK artifacts. Bind them per address in a
//! [`ContractModuleRegistry`], or resolve them on demand with a
//! host-implemented [`ContractModuleProviderDelegate`], then attach the
//! [`ContractModuleProvider`] with
//! [`crate::builtin_providers::ContractProvidersBuilder::with_contract_modules`].
//! Calls made through a bundle carrying it run the whole call tree and
//! put every call in one transaction.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use moonproof_contracts::providers::{
    ContractModule as RustContractModule, ContractModuleProvider as RustContractModuleProvider,
    ContractModuleRegistry as RustContractModuleRegistry,
};
use moonproof_ledger::coin_structure::contract::ContractAddress;

use crate::error::RuntimeError;
use crate::providers::ZkConfigProvider;
use crate::runtime_ir::RuntimeIrHandle;

fn address_of(bytes: &[u8]) -> Result<ContractAddress, RuntimeError> {
    let raw: [u8; 32] = bytes.try_into().map_err(|_| {
        RuntimeError::runtime(format!(
            "a contract address is 32 bytes, got {}",
            bytes.len()
        ))
    })?;
    Ok(ContractAddress(
        moonproof_ledger::base_crypto::hash::HashOutput(raw),
    ))
}

/// A compiled contract a cross-contract call can run: its runtime IR
/// and the provider of its ZK artifacts.
#[derive(uniffi::Object)]
pub struct ContractModule {
    inner: RustContractModule,
}

#[uniffi::export]
impl ContractModule {
    #[uniffi::constructor]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        ir: Arc<RuntimeIrHandle>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        zk_config: Arc<ZkConfigProvider>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: RustContractModule {
                ir: ir.inner.clone(),
                zk_config: zk_config.inner.clone(),
            },
        })
    }
}

/// A fixed address-to-module map.
#[derive(uniffi::Object)]
pub struct ContractModuleRegistry {
    inner: Mutex<RustContractModuleRegistry>,
}

#[uniffi::export]
impl ContractModuleRegistry {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(RustContractModuleRegistry::new()),
        })
    }

    /// Bind `module` to the contract at `contract_address` (32 raw
    /// bytes).
    pub fn insert(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        contract_address: Vec<u8>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        module: Arc<ContractModule>,
    ) -> Result<(), RuntimeError> {
        let address = address_of(&contract_address)?;
        self.inner
            .lock()
            .expect("registry mutex poisoned")
            .insert(address, module.inner.clone());
        Ok(())
    }
}

/// Resolves a callee's code on demand: given its 32-byte address, the
/// module deployed there, or `None` when this resolver binds nothing
/// there.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait ContractModuleProviderDelegate: Send + Sync {
    async fn resolve(
        &self,
        contract_address: Vec<u8>,
    ) -> Result<Option<Arc<ContractModule>>, RuntimeError>;
}

/// Binds callee addresses to the code deployed there. Construct via a
/// static factory and attach with
/// [`crate::builtin_providers::ContractProvidersBuilder::with_contract_modules`].
#[derive(uniffi::Object)]
pub struct ContractModuleProvider {
    pub(crate) inner: Arc<dyn RustContractModuleProvider>,
}

#[uniffi::export]
impl ContractModuleProvider {
    /// The modules `registry` holds now; later inserts are not seen.
    #[uniffi::constructor]
    pub fn registry(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        registry: Arc<ContractModuleRegistry>,
    ) -> Arc<Self> {
        let snapshot = registry
            .inner
            .lock()
            .expect("registry mutex poisoned")
            .clone();
        Arc::new(Self {
            inner: Arc::new(snapshot),
        })
    }

    /// Wrap a host-implemented [`ContractModuleProviderDelegate`].
    #[uniffi::constructor]
    pub fn from_delegate(delegate: Arc<dyn ContractModuleProviderDelegate>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(ContractModuleProviderAdapter { delegate }),
        })
    }
}

struct ContractModuleProviderAdapter {
    delegate: Arc<dyn ContractModuleProviderDelegate>,
}

impl std::fmt::Debug for ContractModuleProviderAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContractModuleProviderAdapter")
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl RustContractModuleProvider for ContractModuleProviderAdapter {
    async fn resolve(
        &self,
        address: &ContractAddress,
    ) -> moonproof_contracts::Result<Option<RustContractModule>> {
        let module = self
            .delegate
            .resolve(address.0 .0.to_vec())
            .await
            .map_err(moonproof_contracts::ContractRuntimeError::from)?;
        Ok(module.map(|m| m.inner.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Arc<ContractModule>, [u8; 32]);

    #[async_trait]
    impl ContractModuleProviderDelegate for Fixed {
        async fn resolve(
            &self,
            contract_address: Vec<u8>,
        ) -> Result<Option<Arc<ContractModule>>, RuntimeError> {
            Ok((contract_address == self.1).then(|| self.0.clone()))
        }
    }

    fn counter_module() -> Arc<ContractModule> {
        let mut root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        root.pop();
        root.push("test-fixtures/contracts/counter");
        let ir = RuntimeIrHandle::from_path(root.join("runtime-ir.cbor").display().to_string())
            .expect("counter IR loads");
        ContractModule::new(ir, ZkConfigProvider::filesystem(root.display().to_string()))
    }

    #[test]
    fn a_registry_resolves_the_addresses_it_binds() {
        let registry = ContractModuleRegistry::new();
        registry.insert(vec![7; 32], counter_module()).unwrap();
        let provider = ContractModuleProvider::registry(registry);
        let bound = ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput([7; 32]));
        let unbound = ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput([8; 32]));
        let resolve = |a| futures::executor::block_on(provider.inner.resolve(a)).unwrap();
        assert!(resolve(&bound).is_some());
        assert!(resolve(&unbound).is_none());
    }

    #[test]
    fn an_address_must_be_32_bytes() {
        let registry = ContractModuleRegistry::new();
        let err = registry.insert(vec![7; 31], counter_module()).unwrap_err();
        assert!(err.to_string().contains("32 bytes"), "{err}");
    }

    #[test]
    fn a_delegate_resolves_through_the_host() {
        let provider =
            ContractModuleProvider::from_delegate(Arc::new(Fixed(counter_module(), [3; 32])));
        let bound = ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput([3; 32]));
        let unbound = ContractAddress(moonproof_ledger::base_crypto::hash::HashOutput([4; 32]));
        let resolve = |a| futures::executor::block_on(provider.inner.resolve(a)).unwrap();
        assert!(resolve(&bound).is_some());
        assert!(resolve(&unbound).is_none());
    }
}
