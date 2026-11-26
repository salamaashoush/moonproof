//! Cross-contract call support: the code each callee address runs.
//!
//! A circuit that calls another contract needs that contract's runtime
//! IR and ZK artifacts. Bind them per address in a
//! [`ContractModuleRegistry`], or resolve them on demand with
//! [`ContractModuleProvider::from_delegate`], then attach the provider
//! with `ContractProvidersBuilder.withContractModules(...)`. Calls made
//! through a bundle carrying it run the whole call tree and put every
//! call in one transaction.
//!
//! ```ts
//! const registry = new ContractModuleRegistry();
//! registry.insert(calleeAddress, new ContractModule(calleeIr, ZkConfigProvider.filesystem(calleeRoot)));
//! const providers = new ContractProvidersBuilder()
//!   // ...the six required slots...
//!   .withContractModules(ContractModuleProvider.registry(registry))
//!   .build();
//! ```

use std::sync::{Arc, Mutex};

use moonproof_contracts::providers::{
    self as rt, ContractModule as RtContractModule,
    ContractModuleProvider as RtContractModuleProvider,
    ContractModuleRegistry as RtContractModuleRegistry,
};
use moonproof_ledger::coin_structure::contract::ContractAddress;
use napi::bindgen_prelude::*;
use napi::threadsafe_function::ThreadsafeFunction;
use napi_derive::napi;

use crate::callbacks::ZkConfigProvider;

fn address_of(bytes: &[u8]) -> Result<ContractAddress> {
    let raw: [u8; 32] = bytes.try_into().map_err(|_| {
        Error::from_reason(format!(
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
#[napi]
pub struct ContractModule {
    pub(crate) inner: RtContractModule,
}

#[napi]
impl ContractModule {
    /// Build from the contract's `runtime-ir.cbor` bytes and its ZK
    /// artifacts.
    #[napi(constructor)]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        runtime_ir_cbor_bytes: Uint8Array,
        zk_config: &ZkConfigProvider,
    ) -> Result<Self> {
        let ir = moonproof_runtime_ir::from_cbor_slice(runtime_ir_cbor_bytes.as_ref())
            .map_err(|e| Error::from_reason(format!("runtime IR: {e:?}")))?;
        Ok(Self {
            inner: RtContractModule {
                ir: Arc::new(ir),
                zk_config: zk_config.inner.clone(),
            },
        })
    }
}

/// Send-able extractor pulling the module out of a `ContractModule`
/// instance a JS delegate resolves with.
pub struct ContractModuleIn(RtContractModule);

impl TypeName for ContractModuleIn {
    fn type_name() -> &'static str {
        "ContractModule"
    }
    fn value_type() -> napi::ValueType {
        napi::ValueType::Object
    }
}

impl ValidateNapiValue for ContractModuleIn {}

impl FromNapiValue for ContractModuleIn {
    unsafe fn from_napi_value(
        env: napi::sys::napi_env,
        napi_val: napi::sys::napi_value,
    ) -> napi::Result<Self> {
        let mut value = std::ptr::null_mut();
        napi::check_status!(
            unsafe { napi::sys::napi_unwrap(env, napi_val, &raw mut value) },
            "Unwrap ContractModule class instance failed"
        )?;
        let module: &ContractModule = unsafe { &*(value as *const ContractModule) };
        Ok(ContractModuleIn(module.inner.clone()))
    }
}

/// A fixed address-to-module map.
#[napi]
#[derive(Default)]
pub struct ContractModuleRegistry {
    inner: Mutex<RtContractModuleRegistry>,
}

#[napi]
impl ContractModuleRegistry {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind `module` to the contract at `contractAddress` (32 raw
    /// bytes).
    #[napi]
    pub fn insert(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        contract_address: Buffer,
        module: &ContractModule,
    ) -> Result<()> {
        let address = address_of(contract_address.as_ref())?;
        self.inner
            .lock()
            .expect("registry lock poisoned")
            .insert(address, module.inner.clone());
        Ok(())
    }
}

type TsfnResolve =
    ThreadsafeFunction<Buffer, Promise<Option<ContractModuleIn>>, Buffer, Status, false, true, 0>;

/// Binds callee addresses to the code deployed there. Construct via a
/// static factory and attach with
/// `ContractProvidersBuilder.withContractModules(...)`.
#[napi]
pub struct ContractModuleProvider {
    pub(crate) inner: Arc<dyn RtContractModuleProvider>,
}

#[napi]
impl ContractModuleProvider {
    /// The modules `registry` holds now; later inserts are not seen.
    #[napi(factory)]
    pub fn registry(registry: &ContractModuleRegistry) -> Self {
        let snapshot = registry
            .inner
            .lock()
            .expect("registry lock poisoned")
            .clone();
        Self {
            inner: Arc::new(snapshot),
        }
    }

    /// Wrap a host-implemented async resolver: given a callee's 32-byte
    /// address, the module deployed there, or `null` when it binds
    /// nothing there.
    #[napi(
        factory,
        ts_args_type = "resolve: (contractAddress: Buffer) => Promise<ContractModule | null | undefined>"
    )]
    pub fn from_delegate(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "napi passes exported arguments by value"
        )]
        resolve: Function<'_, Buffer, Promise<Option<ContractModuleIn>>>,
    ) -> Result<Self> {
        let tsfn = resolve
            .build_threadsafe_function()
            .callee_handled::<false>()
            .weak::<true>()
            .max_queue_size::<0>()
            .build()?;
        Ok(Self {
            inner: Arc::new(ContractModuleAdapter { cb: Arc::new(tsfn) }),
        })
    }
}

struct ContractModuleAdapter {
    cb: Arc<TsfnResolve>,
}

impl std::fmt::Debug for ContractModuleAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContractModuleAdapter")
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl RtContractModuleProvider for ContractModuleAdapter {
    async fn resolve(
        &self,
        address: &ContractAddress,
    ) -> moonproof_contracts::Result<Option<rt::ContractModule>> {
        let to_err = |e: napi::Error| moonproof_contracts::ContractRuntimeError::Provider {
            provider: "ContractModuleProvider.resolve",
            message: e.to_string(),
        };
        let promise = self
            .cb
            .call_async(Buffer::from(address.0 .0.to_vec()))
            .await
            .map_err(to_err)?;
        Ok(promise.await.map_err(to_err)?.map(|module| module.0))
    }
}
