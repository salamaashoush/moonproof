//! Host-callback adapters — JS delegate that implement the runtime's
//! provider traits.
//!
//! Mirrors `crates/ffi-uniffi/src/runtime_providers.rs`'s callback
//! interfaces, adapted for NAPI-RS via `ThreadsafeFunction`. Hosts
//! construct JS-side classes that implement the per-provider method
//! delegate; this module wraps them as `Arc<dyn TraitName>`-shaped
//! values the runtime can drive.
//!
//! Sync trait + async JS pattern: the runtime's Witnesses trait is
//! sync (the runtime IR driver invokes witnesses inside an active
//! proof-generation pipeline). NAPI-RS's `ThreadsafeFunction` is
//! fundamentally async; we bridge by accepting an async JS callback
//! (returns Promise) and blocking on it via tokio's
//! `Handle::current().block_on(...)`. Works because NAPI-RS gives
//! us a multi-threaded tokio runtime.

use std::sync::Arc;

use midnight_base_crypto::signatures::SigningKey;
use midnight_coin_structure::contract::ContractAddress;
use midnight_onchain_runtime::state::ContractState;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use midnight_storage::db::InMemoryDB;
use moonproof_runtime::providers as rt;
use moonproof_runtime::providers::public_data::ZSwapAndContractState as RtZSwapAndContractState;
use moonproof_runtime::types::{
    BlockHash as RtBlockHash, CircuitId as RtCircuitId,
    ContractStateQueryAt as RtContractStateQueryAt, FinalizedTxData as RtFinalizedTxData,
    PrivateStateId as RtPrivateStateId, ProverKey as RtProverKey, SegmentStatus as RtSegmentStatus,
    TransactionHash as RtTransactionHash, TransactionId as RtTransactionId, TxStatus as RtTxStatus,
    UnshieldedBalance as RtUnshieldedBalance, UnshieldedBalances as RtUnshieldedBalances,
    VerifierKey as RtVerifierKey, Zkir as RtZkir,
};
use moonproof_runtime::witnesses::{WitnessResult, Witnesses as RtWitnesses};
use moonproof_runtime::IrDriverError;
use moonproof_runtime::{ContractRuntimeError, Result as RtResult};
use napi::bindgen_prelude::*;
use napi::threadsafe_function::ThreadsafeFunction;
use napi_derive::napi;
// Used by the typed-handle threadsafe-function transformer below.
#[allow(unused_imports)]
use napi::bindgen_prelude::{FnArgs, JavaScriptClassExt, Reference};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

// ============================================================================
// Witnesses
// ============================================================================

/// JS-side witness invocation result. The values cross as native
/// JS types via [`NapiRuntimeValue`] — no JSON-string round-trip,
/// so byte buffers stay `Uint8Array`, structs stay objects, and
/// large unsigned integers stay `bigint`.
#[napi(object)]
pub struct WitnessInvocation {
    /// Value the circuit observes.
    pub observed: crate::NapiRuntimeValue,
    /// Next private state to thread into the next call.
    pub next_private_state: crate::NapiRuntimeValue,
}

#[napi(object)]
pub struct WitnessInvokeArgs {
    pub witness_name: String,
    pub args: crate::NapiRuntimeValue,
    pub private_state: crate::NapiRuntimeValue,
}

type TsfnInvoke = ThreadsafeFunction<
    WitnessInvokeArgs,
    Promise<WitnessInvocation>,
    WitnessInvokeArgs,
    Status,
    false,
    true,
    0,
>;

/// Host-implemented witness callback. Construct from a single async
/// JS function that takes `{witnessName, argsJson, privateStateJson}`
/// and returns `{observedJson, nextPrivateStateJson}`.
#[napi]
pub struct Witnesses {
    invoke_cb: Arc<TsfnInvoke>,
}

#[napi]
impl Witnesses {
    #[napi(constructor)]
    pub fn new(
        invoke: Function<'_, WitnessInvokeArgs, Promise<WitnessInvocation>>,
    ) -> Result<Self> {
        let tsfn = invoke
            .build_threadsafe_function()
            .callee_handled::<false>()
            .weak::<true>()
            .max_queue_size::<0>()
            .build()?;
        Ok(Self {
            invoke_cb: Arc::new(tsfn),
        })
    }
}

impl Witnesses {
    pub(crate) fn as_runtime(&self) -> Arc<dyn RtWitnesses> {
        Arc::new(WitnessesAdapter {
            invoke: Arc::clone(&self.invoke_cb),
        })
    }

    /// Concrete-type accessor used by the entry points module so the
    /// `IrExecutable<WitnessesAdapter>` generic parameter resolves.
    pub(crate) fn as_runtime_adapter(&self) -> Arc<WitnessesAdapter> {
        Arc::new(WitnessesAdapter {
            invoke: Arc::clone(&self.invoke_cb),
        })
    }
}

pub(crate) struct WitnessesAdapter {
    invoke: Arc<TsfnInvoke>,
}

impl std::fmt::Debug for WitnessesAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WitnessesAdapter").finish_non_exhaustive()
    }
}

impl RtWitnesses for WitnessesAdapter {
    fn invoke(
        &self,
        witness_name: &str,
        args: &moonproof_runtime_ir::RuntimeValue,
        private_state: &moonproof_runtime_ir::RuntimeValue,
    ) -> std::result::Result<WitnessResult, IrDriverError> {
        // RuntimeValue crosses NAPI as native JS types via the
        // `NapiRuntimeValue` wrapper — Bytes stay Uint8Array, Int
        // stays bigint, Object stays plain object. No JSON layer.
        let cb = Arc::clone(&self.invoke);
        let payload = WitnessInvokeArgs {
            witness_name: witness_name.to_string(),
            args: crate::NapiRuntimeValue(args.clone()),
            private_state: crate::NapiRuntimeValue(private_state.clone()),
        };
        let result = tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async move {
                let promise = cb
                    .call_async(payload)
                    .await
                    .map_err(|e| IrDriverError::Witness(format!("invoke ts call: {e}")))?;
                promise
                    .await
                    .map_err(|e| IrDriverError::Witness(format!("invoke promise: {e}")))
            })
        })?;
        Ok(WitnessResult {
            observed: result.observed.0,
            next_private_state: result.next_private_state.0,
        })
    }
}

// ============================================================================
// Helper macro: define a single-method async callback adapter.
// ============================================================================

fn rt_provider_err<E: std::fmt::Display>(context: &'static str, e: E) -> ContractRuntimeError {
    ContractRuntimeError::Provider {
        provider: context,
        message: e.to_string(),
    }
}

// ============================================================================
// Typed transaction phase handles
//
// Host-facing `#[napi]` class wrappers around the runtime's typed
// `tx_phase::{UnprovenTx, ProvenTx, FinalizedTx}` newtypes plus
// `In<...>` extractor newtypes that custom-impl `FromNapiValue` so the
// adapter can pull `Arc<rt_phase::*>` out of a JS class instance on
// the JS thread (where `napi_unwrap` is sound) before crossing back to
// the awaiting Rust task. This sidesteps `Reference<T>` /
// `ExternalRef<T>` being `!Send` — the only thing crossing the thread
// boundary is the `Send`-friendly `Arc<rt_phase::*>`.
//
// Outgoing direction (Rust → JS): the threadsafe-function transformer
// runs on the JS thread, has `Env`, and uses `JavaScriptClassExt
// ::into_reference` to build a `Reference<UnprovenTx>` (etc.) that the
// JS callback receives as a class instance. See `ProofProvider::new`.
// ============================================================================

use moonproof_runtime::tx_phase::{
    FinalizedTx as RtFinalizedTx, ProvenTx as RtProvenTx, UnprovenTx as RtUnprovenTx,
};

/// Pre-prove transaction phase handle. Wrap a freshly-loaded buffer
/// with [`UnprovenTx::from_bytes`]; reach back to the wire form with
/// [`UnprovenTx::to_bytes`].
#[napi]
pub struct UnprovenTx {
    inner: Arc<RtUnprovenTx>,
}

#[napi]
impl UnprovenTx {
    /// Reconstruct from tagged-serialised bytes.
    #[napi(factory)]
    pub fn from_bytes(bytes: Buffer) -> Result<Self> {
        let inner = RtUnprovenTx::from_tagged_bytes(bytes.as_ref())
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    /// Tagged-serialised bytes. Lazy + cached.
    #[napi]
    pub fn to_bytes(&self) -> Result<Buffer> {
        let v = self
            .inner
            .to_tagged_bytes()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Buffer::from(v))
    }
}

/// Post-prove, pre-bind transaction phase handle.
#[napi]
pub struct ProvenTx {
    inner: Arc<RtProvenTx>,
}

#[napi]
impl ProvenTx {
    #[napi(factory)]
    pub fn from_bytes(bytes: Buffer) -> Result<Self> {
        let inner = RtProvenTx::from_tagged_bytes(bytes.as_ref())
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    #[napi]
    pub fn to_bytes(&self) -> Result<Buffer> {
        let v = self
            .inner
            .to_tagged_bytes()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Buffer::from(v))
    }
}

/// Sealed, wire-format transaction phase handle.
#[napi]
pub struct FinalizedTx {
    inner: Arc<RtFinalizedTx>,
}

#[napi]
impl FinalizedTx {
    #[napi(factory)]
    pub fn from_bytes(bytes: Buffer) -> Result<Self> {
        let inner = RtFinalizedTx::from_tagged_bytes(bytes.as_ref())
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(inner),
        })
    }

    #[napi]
    pub fn to_bytes(&self) -> Result<Buffer> {
        let v = self
            .inner
            .to_tagged_bytes()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Buffer::from(v))
    }
}

// --- Send-friendly extractors that pull Arc<rt_phase::*> out of a JS class ---

fn unwrap_arc<T: Clone>(arc: Arc<T>) -> T {
    match Arc::try_unwrap(arc) {
        Ok(v) => v,
        Err(arc) => (*arc).clone(),
    }
}

/// Internal Send-able wrapper that converts a `ProvenTx` JS class
/// instance back into an owned `Arc<RtProvenTx>` on the JS thread.
pub struct ProvenTxIn(Arc<RtProvenTx>);

impl TypeName for ProvenTxIn {
    fn type_name() -> &'static str {
        "ProvenTx"
    }
    fn value_type() -> napi::ValueType {
        napi::ValueType::Object
    }
}

impl ValidateNapiValue for ProvenTxIn {}

impl FromNapiValue for ProvenTxIn {
    unsafe fn from_napi_value(
        env: napi::sys::napi_env,
        napi_val: napi::sys::napi_value,
    ) -> napi::Result<Self> {
        let mut value = std::ptr::null_mut();
        napi::check_status!(
            unsafe { napi::sys::napi_unwrap(env, napi_val, &mut value) },
            "Unwrap ProvenTx class instance failed"
        )?;
        let class_ref: &ProvenTx = unsafe { &*(value as *const ProvenTx) };
        Ok(ProvenTxIn(class_ref.inner.clone()))
    }
}

/// Internal Send-able wrapper that converts a `FinalizedTx` JS class
/// instance back into an owned `Arc<RtFinalizedTx>` on the JS thread.
pub struct FinalizedTxIn(Arc<RtFinalizedTx>);

impl TypeName for FinalizedTxIn {
    fn type_name() -> &'static str {
        "FinalizedTx"
    }
    fn value_type() -> napi::ValueType {
        napi::ValueType::Object
    }
}

impl ValidateNapiValue for FinalizedTxIn {}

impl FromNapiValue for FinalizedTxIn {
    unsafe fn from_napi_value(
        env: napi::sys::napi_env,
        napi_val: napi::sys::napi_value,
    ) -> napi::Result<Self> {
        let mut value = std::ptr::null_mut();
        napi::check_status!(
            unsafe { napi::sys::napi_unwrap(env, napi_val, &mut value) },
            "Unwrap FinalizedTx class instance failed"
        )?;
        let class_ref: &FinalizedTx = unsafe { &*(value as *const FinalizedTx) };
        Ok(FinalizedTxIn(class_ref.inner.clone()))
    }
}

// ============================================================================
// ProofProvider
// ============================================================================

/// Wire shape of a `prove_tx` invocation.
///
/// - **Outgoing data type** (Rust → JS): `(Arc<RtUnprovenTx>, Option<i64>)`.
///   Held by Rust until the threadsafe-function dispatcher hands it to
///   the JS thread.
/// - **JS-visible args**: `(unprovenTx: UnprovenTx, timeoutMs: number | null)`.
///   The `UnprovenTx` class instance is constructed in the
///   `build_callback` transformer (see `ProofProvider::new`) — that
///   runs on the JS thread, where `Env` is available.
/// - **JS return**: `Promise<ProvenTx>` — host returns a `ProvenTx`
///   class instance. `ProvenTxIn` is the Send-able extractor that
///   pulls the inner `Arc<RtProvenTx>` out on the JS thread.
type ProveTxData = (Arc<RtUnprovenTx>, Option<i64>);
type ProveTxJsArgs = FnArgs<(Reference<UnprovenTx>, Option<i64>)>;

type TsfnProveTx =
    ThreadsafeFunction<ProveTxData, Promise<ProvenTxIn>, ProveTxJsArgs, Status, false, true, 0>;

/// ZK-proof provider. Construct via a static factory:
/// [`Self::in_process`] for in-process proving via a fresh
/// `ProverEngine`; [`Self::from`] to plug a host-implemented
/// async function (remote HTTP proof server, dApp connector, custom).
#[napi]
pub struct ProofProvider {
    pub(crate) inner: Arc<dyn rt::proof::ProofProvider>,
}

#[napi]
impl ProofProvider {
    /// Wrap a host-implemented async `(unprovenTx, timeoutMs?) =>
    /// Promise<provenTx>` callback.
    #[napi(factory)]
    pub fn from_delegate(
        delegate: Function<'_, ProveTxJsArgs, Promise<ProvenTxIn>>,
    ) -> Result<Self> {
        let tsfn = delegate
            .build_threadsafe_function::<ProveTxData>()
            .callee_handled::<false>()
            .weak::<true>()
            .max_queue_size::<0>()
            .build_callback(|ctx| {
                let (arc, ttl) = ctx.value;
                let class = UnprovenTx { inner: arc };
                let reference = class.into_reference(ctx.env)?;
                Ok(FnArgs::from((reference, ttl)))
            })?;
        let adapter = ProofAdapter {
            cb: Arc::new(tsfn),
        };
        Ok(Self {
            inner: Arc::new(adapter),
        })
    }

    /// In-process ZK proving via a fresh `ProverEngine::from_env()`.
    /// Built-in ZSwap / Dust circuit key resolution is automatic.
    /// Suitable for deploys + maintenance txs.
    #[napi(factory)]
    pub fn in_process() -> Result<Self> {
        let engine = moonproof_prover::ProverEngine::from_env()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        let provider = moonproof_prover::EngineProvingProvider::new(Arc::new(engine));
        Ok(Self {
            inner: Arc::new(rt::in_process_proof::InProcessProofProvider::new(provider)),
        })
    }

    /// In-process ZK proving with attached [`ZkConfigProvider`] for
    /// contract-circuit key resolution. Required for call-tx proving.
    #[napi(factory)]
    pub fn in_process_with_zk_config(zk_config: &ZkConfigProvider) -> Result<Self> {
        let engine = moonproof_prover::ProverEngine::from_env()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        let provider = moonproof_prover::EngineProvingProvider::new(Arc::new(engine));
        let inner = rt::in_process_proof::InProcessProofProvider::new(provider)
            .with_zk_config(zk_config.inner.clone());
        Ok(Self {
            inner: Arc::new(inner),
        })
    }
}

struct ProofAdapter {
    cb: Arc<TsfnProveTx>,
}

impl std::fmt::Debug for ProofAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProofAdapter").finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl rt::proof::ProofProvider for ProofAdapter {
    async fn prove_tx(
        &self,
        tx: RtUnprovenTx,
        config: &rt::proof::ProveTxConfig,
    ) -> RtResult<RtProvenTx> {
        let payload: ProveTxData = (Arc::new(tx), config.timeout_ms.map(|v| v as i64));
        let promise = self
            .cb
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("ProofProvider.prove_tx", e))?;
        let proven = promise
            .await
            .map_err(|e| rt_provider_err("ProofProvider.prove_tx", e))?;
        Ok(unwrap_arc(proven.0))
    }
}

// ============================================================================
// WalletProvider
// ============================================================================

/// Wire shape mirrors `ProofProvider` — typed-handle in (`ProvenTx`),
/// typed-handle out (`FinalizedTx`).
type BalanceTxData = (Arc<RtProvenTx>, Option<i64>);
type BalanceTxJsArgs = FnArgs<(Reference<ProvenTx>, Option<i64>)>;

type TsfnBalanceTx = ThreadsafeFunction<
    BalanceTxData,
    Promise<FinalizedTxIn>,
    BalanceTxJsArgs,
    Status,
    false,
    true,
    0,
>;

/// Wallet provider — balances proven txs + exposes Zswap public keys.
#[napi]
pub struct WalletProvider {
    pub(crate) inner: Arc<dyn rt::wallet::WalletProvider>,
}

#[napi]
impl WalletProvider {
    /// Wrap a host-implemented async `(provenTx, ttlMs?) =>
    /// Promise<finalizedTx>` callback. Coin / encryption public keys
    /// are 32-byte buffers cached at construction.
    #[napi(factory)]
    pub fn from_delegate(
        coin_public_key: Buffer,
        encryption_public_key: Buffer,
        delegate: Function<'_, BalanceTxJsArgs, Promise<FinalizedTxIn>>,
    ) -> Result<Self> {
        let coin_pk = <[u8; 32]>::try_from(&coin_public_key[..])
            .map_err(|_| Error::from_reason("coin_public_key: expected 32 bytes"))?;
        let enc_pk = <[u8; 32]>::try_from(&encryption_public_key[..])
            .map_err(|_| Error::from_reason("encryption_public_key: expected 32 bytes"))?;
        let tsfn = delegate
            .build_threadsafe_function::<BalanceTxData>()
            .callee_handled::<false>()
            .weak::<true>()
            .max_queue_size::<0>()
            .build_callback(|ctx| {
                let (arc, ttl) = ctx.value;
                let class = ProvenTx { inner: arc };
                let reference = class.into_reference(ctx.env)?;
                Ok(FnArgs::from((reference, ttl)))
            })?;
        let adapter = WalletAdapter {
            cb: Arc::new(tsfn),
            coin_pk,
            enc_pk,
        };
        Ok(Self {
            inner: Arc::new(adapter),
        })
    }

    /// Stateless wallet — seals a proven contract tx and exposes the
    /// caller's Zswap coin / encryption public keys. Suitable for
    /// tests + flows that drive contracts without dust-fee balancing.
    #[napi(factory)]
    pub fn stateless(coin_public_key: Buffer, encryption_public_key: Buffer) -> Result<Self> {
        let coin_pk = <[u8; 32]>::try_from(&coin_public_key[..])
            .map_err(|_| Error::from_reason("coin_public_key: expected 32 bytes"))?;
        let enc_pk = <[u8; 32]>::try_from(&encryption_public_key[..])
            .map_err(|_| Error::from_reason("encryption_public_key: expected 32 bytes"))?;
        let cpk = moonproof_runtime::types::CoinPublicKey(coin_pk);
        let epk = moonproof_runtime::types::EncPublicKey(enc_pk);
        Ok(Self {
            inner: Arc::new(rt::facade_wallet::FacadeWalletProvider::new(cpk, epk)),
        })
    }

    /// All-zero keys — convenient default for tests that drive
    /// stateless contracts (no coin outputs, no encryption addressing).
    #[napi(factory)]
    pub fn stateless_zero_keys() -> Self {
        Self {
            inner: Arc::new(rt::facade_wallet::FacadeWalletProvider::zero_keys()),
        }
    }

    /// Caller's Zswap coin public key (32 bytes).
    #[napi]
    pub fn coin_public_key(&self) -> Buffer {
        use moonproof_runtime::providers::WalletProvider;
        Buffer::from(self.inner.coin_public_key().0.to_vec())
    }

    /// Caller's Zswap encryption public key (32 bytes).
    #[napi]
    pub fn encryption_public_key(&self) -> Buffer {
        use moonproof_runtime::providers::WalletProvider;
        Buffer::from(self.inner.encryption_public_key().0.to_vec())
    }
}

struct WalletAdapter {
    cb: Arc<TsfnBalanceTx>,
    coin_pk: [u8; 32],
    enc_pk: [u8; 32],
}

impl std::fmt::Debug for WalletAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WalletAdapter").finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl rt::wallet::WalletProvider for WalletAdapter {
    async fn balance_tx(
        &self,
        tx: RtProvenTx,
        ttl_ms: Option<i64>,
    ) -> RtResult<RtFinalizedTx> {
        let payload: BalanceTxData = (Arc::new(tx), ttl_ms);
        let promise = self
            .cb
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("WalletProvider.balance_tx", e))?;
        let finalized = promise
            .await
            .map_err(|e| rt_provider_err("WalletProvider.balance_tx", e))?;
        Ok(unwrap_arc(finalized.0))
    }

    fn coin_public_key(&self) -> moonproof_runtime::types::CoinPublicKey {
        moonproof_runtime::types::CoinPublicKey(self.coin_pk)
    }

    fn encryption_public_key(&self) -> moonproof_runtime::types::EncPublicKey {
        moonproof_runtime::types::EncPublicKey(self.enc_pk)
    }
}

// ============================================================================
// MidnightProvider
// ============================================================================

/// Outgoing data: `Arc<RtFinalizedTx>`. JS callback receives a
/// `FinalizedTx` class instance, returns `Promise<string>` (chain tx id).
type SubmitTxData = Arc<RtFinalizedTx>;
type SubmitTxJsArgs = Reference<FinalizedTx>;

type TsfnSubmitTx = ThreadsafeFunction<
    SubmitTxData,
    Promise<String>,
    SubmitTxJsArgs,
    Status,
    false,
    true,
    0,
>;

/// Midnight node tx-submission provider.
#[napi]
pub struct MidnightProvider {
    pub(crate) inner: Arc<dyn rt::midnight::MidnightProvider>,
}

#[napi]
impl MidnightProvider {
    /// Wrap a host-implemented async `(finalizedTx) =>
    /// Promise<txIdString>` callback.
    #[napi(factory)]
    pub fn from_delegate(delegate: Function<'_, SubmitTxJsArgs, Promise<String>>) -> Result<Self> {
        let tsfn = delegate
            .build_threadsafe_function::<SubmitTxData>()
            .callee_handled::<false>()
            .weak::<true>()
            .max_queue_size::<0>()
            .build_callback(|ctx| {
                let class = FinalizedTx { inner: ctx.value };
                class.into_reference(ctx.env)
            })?;
        let adapter = MidnightAdapter {
            cb: Arc::new(tsfn),
        };
        Ok(Self {
            inner: Arc::new(adapter),
        })
    }

    /// Submit txs via the given Polkadot node WebSocket URL. Default
    /// lifecycle wait stage is `InBlock`. Stage strings:
    /// `"Submitted"` / `"InBlock"` / `"Finalized"`.
    #[napi(factory)]
    pub async fn node_client(node_url: String) -> Result<Self> {
        use moonproof_node_client::{Config, PolkadotNodeClient};
        let parsed = url::Url::parse(&node_url)
            .map_err(|e| Error::from_reason(format!("parse node URL: {e}")))?;
        let client = PolkadotNodeClient::connect(Config::new(parsed))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(rt::node_client_midnight::NodeClientMidnightProvider::new(
                Arc::new(client),
            )),
        })
    }

    /// Submit txs via the given Polkadot node URL with an explicit
    /// lifecycle stage to wait for. Stage strings:
    /// `"Submitted"` / `"InBlock"` / `"Finalized"`.
    #[napi(factory)]
    pub async fn node_client_with_wait(node_url: String, stage: String) -> Result<Self> {
        use moonproof_node_client::{Config, PolkadotNodeClient, SubmissionStage};
        let parsed = url::Url::parse(&node_url)
            .map_err(|e| Error::from_reason(format!("parse node URL: {e}")))?;
        let stage = match stage.as_str() {
            "Submitted" => SubmissionStage::Submitted,
            "InBlock" => SubmissionStage::InBlock,
            "Finalized" => SubmissionStage::Finalized,
            other => {
                return Err(Error::from_reason(format!(
                    "unknown stage `{other}` (expected Submitted / InBlock / Finalized)"
                )))
            }
        };
        let client = PolkadotNodeClient::connect(Config::new(parsed))
            .await
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(
                rt::node_client_midnight::NodeClientMidnightProvider::new(Arc::new(client))
                    .with_wait_stage(stage),
            ),
        })
    }
}

struct MidnightAdapter {
    cb: Arc<TsfnSubmitTx>,
}

impl std::fmt::Debug for MidnightAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MidnightAdapter").finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl rt::midnight::MidnightProvider for MidnightAdapter {
    async fn submit_tx(&self, tx: RtFinalizedTx) -> RtResult<RtTransactionId> {
        let payload: SubmitTxData = Arc::new(tx);
        let promise = self
            .cb
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("MidnightProvider.submit_tx", e))?;
        let tx_id_str = promise
            .await
            .map_err(|e| rt_provider_err("MidnightProvider.submit_tx", e))?;
        Ok(RtTransactionId(tx_id_str))
    }
}

// ============================================================================
// ZkConfigProvider
// ============================================================================

type TsfnGetBuf = ThreadsafeFunction<String, Promise<Buffer>, String, Status, false, true, 0>;

/// ZK-config provider — resolves ZK artifacts (zkir, prover key,
/// verifier key) per circuit id.
#[napi]
pub struct ZkConfigProvider {
    pub(crate) inner: Arc<dyn rt::zk_config::ZkConfigProvider>,
}

#[napi]
impl ZkConfigProvider {
    /// Wrap host-implemented async delegate (one per artefact):
    /// `get_zkir(circuitId) -> Promise<Buffer>`,
    /// `get_prover_key(circuitId) -> Promise<Buffer>`,
    /// `get_verifier_key(circuitId) -> Promise<Buffer>`.
    #[napi(factory)]
    pub fn from_delegate(
        get_zkir: Function<'_, String, Promise<Buffer>>,
        get_prover_key: Function<'_, String, Promise<Buffer>>,
        get_verifier_key: Function<'_, String, Promise<Buffer>>,
    ) -> Result<Self> {
        let mk = |f: Function<'_, String, Promise<Buffer>>| -> Result<Arc<TsfnGetBuf>> {
            Ok(Arc::new(
                f.build_threadsafe_function()
                    .callee_handled::<false>()
                    .weak::<true>()
                    .max_queue_size::<0>()
                    .build()?,
            ))
        };
        let adapter = ZkConfigAdapter {
            zkir: mk(get_zkir)?,
            prover: mk(get_prover_key)?,
            verifier: mk(get_verifier_key)?,
        };
        Ok(Self {
            inner: Arc::new(adapter),
        })
    }

    /// Filesystem-backed provider — reads compactc artifacts from
    /// `<root>/zkir/<circuit>.bzkir`,
    /// `<root>/keys/<circuit>.{prover,verifier}`.
    #[napi(factory)]
    pub fn filesystem(root: String) -> Self {
        Self {
            inner: Arc::new(rt::fs_zk_config::FileSystemZkConfigProvider::new(
                std::path::PathBuf::from(root),
            )),
        }
    }
}

struct ZkConfigAdapter {
    zkir: Arc<TsfnGetBuf>,
    prover: Arc<TsfnGetBuf>,
    verifier: Arc<TsfnGetBuf>,
}

impl std::fmt::Debug for ZkConfigAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZkConfigAdapter").finish_non_exhaustive()
    }
}

async fn fetch_buf(
    cb: &Arc<TsfnGetBuf>,
    circuit_id: String,
    ctx: &'static str,
) -> RtResult<Vec<u8>> {
    let promise = cb
        .call_async(circuit_id)
        .await
        .map_err(|e| rt_provider_err(ctx, e))?;
    let buf = promise.await.map_err(|e| rt_provider_err(ctx, e))?;
    Ok(buf.to_vec())
}

#[async_trait::async_trait]
impl rt::zk_config::ZkConfigProvider for ZkConfigAdapter {
    async fn get_zkir(&self, circuit_id: &RtCircuitId) -> RtResult<RtZkir> {
        let bytes = fetch_buf(
            &self.zkir,
            circuit_id.as_str().to_string(),
            "ZkConfigProvider.get_zkir",
        )
        .await?;
        Ok(RtZkir(bytes))
    }

    async fn get_prover_key(&self, circuit_id: &RtCircuitId) -> RtResult<RtProverKey> {
        let bytes = fetch_buf(
            &self.prover,
            circuit_id.as_str().to_string(),
            "ZkConfigProvider.get_prover_key",
        )
        .await?;
        Ok(RtProverKey(bytes))
    }

    async fn get_verifier_key(&self, circuit_id: &RtCircuitId) -> RtResult<RtVerifierKey> {
        let bytes = fetch_buf(
            &self.verifier,
            circuit_id.as_str().to_string(),
            "ZkConfigProvider.get_verifier_key",
        )
        .await?;
        Ok(RtVerifierKey(bytes))
    }
}

// ============================================================================
// LoggerProvider
// ============================================================================

#[napi(object)]
pub struct LogEvent {
    /// Level name: "Trace" / "Debug" / "Info" / "Warn" / "Error".
    pub level: String,
    pub message: String,
}

type TsfnLog = ThreadsafeFunction<LogEvent, Promise<()>, LogEvent, Status, false, true, 0>;

/// Optional logger — host-attachable observability sink.
#[napi]
pub struct LoggerProvider {
    pub(crate) inner: Arc<dyn rt::logger::LoggerProvider>,
}

#[napi]
impl LoggerProvider {
    /// Wrap a host-implemented async `(LogEvent) => Promise<void>`
    /// callback. Logger calls fire-and-forget; the host's promise is
    /// not awaited.
    #[napi(factory)]
    pub fn from_delegate(delegate: Function<'_, LogEvent, Promise<()>>) -> Result<Self> {
        let tsfn = delegate
            .build_threadsafe_function()
            .callee_handled::<false>()
            .weak::<true>()
            .max_queue_size::<0>()
            .build()?;
        let adapter = LoggerAdapter {
            cb: Arc::new(tsfn),
        };
        Ok(Self {
            inner: Arc::new(adapter),
        })
    }
}

struct LoggerAdapter {
    cb: Arc<TsfnLog>,
}

impl std::fmt::Debug for LoggerAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoggerAdapter").finish_non_exhaustive()
    }
}

impl rt::logger::LoggerProvider for LoggerAdapter {
    fn log(&self, level: rt::logger::LogLevel, message: &str) {
        let payload = LogEvent {
            level: format!("{level:?}"),
            message: message.to_string(),
        };
        // Logger calls don't await — fire-and-forget.
        let _ = self.cb.call(
            payload,
            napi::threadsafe_function::ThreadsafeFunctionCallMode::Blocking,
        );
    }
}

// ============================================================================
// Tagged-serialize helpers — orphan-rule pattern for ledger types that
// can't ride the FFI wire directly (ContractAddress, SigningKey,
// ContractState).
// ============================================================================

fn rt_ser<T>(value: &T, context: &'static str) -> RtResult<Vec<u8>>
where
    T: midnight_serialize::Serializable + midnight_serialize::Tagged,
{
    let mut buf = Vec::with_capacity(256);
    tagged_serialize(value, &mut buf)
        .map_err(|source| ContractRuntimeError::Serialize { context, source })?;
    Ok(buf)
}

fn rt_de<T>(bytes: &[u8], context: &'static str) -> RtResult<T>
where
    T: midnight_serialize::Deserializable + midnight_serialize::Tagged,
{
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes))
        .map_err(|source| ContractRuntimeError::Deserialize { context, source })
}

// ============================================================================
// PrivateStateProvider — host-implemented PrivateStateProvider.
//
// The trait has 13 async methods. Each becomes its own threadsafe
// function in the constructor; the adapter dispatches per-method to
// the matching callback.
//
// Wire shape: ContractAddress + SigningKey ride as tagged-serialize
// Buffers; private-state blobs are opaque Buffers; the
// export/import options + records ride as typed `#[napi(object)]`
// records that mirror the runtime crate's option / result shapes.
// ============================================================================

/// Conflict resolution for private-state / signing-key imports.
/// Mirror of the runtime's `ImportConflictStrategy`.
#[napi(string_enum)]
#[derive(Debug, Clone, Copy)]
pub enum ImportConflictStrategy {
    Skip,
    Overwrite,
    Error,
}

impl From<ImportConflictStrategy> for rt::ImportConflictStrategy {
    fn from(v: ImportConflictStrategy) -> Self {
        match v {
            ImportConflictStrategy::Skip => Self::Skip,
            ImportConflictStrategy::Overwrite => Self::Overwrite,
            ImportConflictStrategy::Error => Self::Error,
        }
    }
}

impl From<rt::ImportConflictStrategy> for ImportConflictStrategy {
    fn from(v: rt::ImportConflictStrategy) -> Self {
        match v {
            rt::ImportConflictStrategy::Skip => Self::Skip,
            rt::ImportConflictStrategy::Overwrite => Self::Overwrite,
            rt::ImportConflictStrategy::Error => Self::Error,
        }
    }
}

/// Encrypted bundle returned by `export_private_states`.
#[napi(object)]
#[derive(Clone)]
pub struct PrivateStateExport {
    pub format: String,
    pub encrypted_payload: String,
    pub salt: String,
}

impl From<rt::PrivateStateExport> for PrivateStateExport {
    fn from(v: rt::PrivateStateExport) -> Self {
        Self {
            format: v.format,
            encrypted_payload: v.encrypted_payload,
            salt: v.salt,
        }
    }
}

impl From<PrivateStateExport> for rt::PrivateStateExport {
    fn from(v: PrivateStateExport) -> Self {
        Self {
            format: v.format,
            encrypted_payload: v.encrypted_payload,
            salt: v.salt,
        }
    }
}

/// Encrypted bundle returned by `export_signing_keys`.
#[napi(object)]
#[derive(Clone)]
pub struct SigningKeyExport {
    pub format: String,
    pub encrypted_payload: String,
    pub salt: String,
}

impl From<rt::SigningKeyExport> for SigningKeyExport {
    fn from(v: rt::SigningKeyExport) -> Self {
        Self {
            format: v.format,
            encrypted_payload: v.encrypted_payload,
            salt: v.salt,
        }
    }
}

impl From<SigningKeyExport> for rt::SigningKeyExport {
    fn from(v: SigningKeyExport) -> Self {
        Self {
            format: v.format,
            encrypted_payload: v.encrypted_payload,
            salt: v.salt,
        }
    }
}

/// Options for `export_private_states` / `export_signing_keys`.
/// `max_entries` is `usize` on the runtime side; rides as `i64`
/// (truncated to non-negative) on the wire.
#[napi(object)]
#[derive(Clone)]
pub struct ExportOptions {
    pub password: Option<String>,
    pub max_entries: Option<i64>,
}

fn max_entries_to_usize(v: Option<i64>) -> Option<usize> {
    v.map(|n| usize::try_from(n.max(0)).unwrap_or(usize::MAX))
}

fn max_entries_from_usize(v: Option<usize>) -> Option<i64> {
    v.map(|n| i64::try_from(n).unwrap_or(i64::MAX))
}

impl From<ExportOptions> for rt::ExportPrivateStatesOptions {
    fn from(v: ExportOptions) -> Self {
        Self {
            password: v.password,
            max_states: max_entries_to_usize(v.max_entries),
        }
    }
}

impl From<&rt::ExportPrivateStatesOptions> for ExportOptions {
    fn from(v: &rt::ExportPrivateStatesOptions) -> Self {
        Self {
            password: v.password.clone(),
            max_entries: max_entries_from_usize(v.max_states),
        }
    }
}

impl From<&rt::private_state::ExportSigningKeysOptions> for ExportOptions {
    fn from(v: &rt::private_state::ExportSigningKeysOptions) -> Self {
        Self {
            password: v.password.clone(),
            max_entries: max_entries_from_usize(v.max_keys),
        }
    }
}

/// Options for `import_private_states` / `import_signing_keys`.
#[napi(object)]
#[derive(Clone)]
pub struct ImportOptions {
    pub password: Option<String>,
    pub conflict_strategy: Option<ImportConflictStrategy>,
    pub max_entries: Option<i64>,
}

impl From<&rt::ImportPrivateStatesOptions> for ImportOptions {
    fn from(v: &rt::ImportPrivateStatesOptions) -> Self {
        Self {
            password: v.password.clone(),
            conflict_strategy: Some(v.conflict_strategy.into()),
            max_entries: max_entries_from_usize(v.max_states),
        }
    }
}

impl From<&rt::private_state::ImportSigningKeysOptions> for ImportOptions {
    fn from(v: &rt::private_state::ImportSigningKeysOptions) -> Self {
        Self {
            password: v.password.clone(),
            conflict_strategy: Some(v.conflict_strategy.into()),
            max_entries: max_entries_from_usize(v.max_keys),
        }
    }
}

/// Result of `import_private_states` / `import_signing_keys`.
#[napi(object)]
#[derive(Clone, Copy, Default)]
pub struct ImportResult {
    pub imported: i64,
    pub skipped: i64,
    pub overwritten: i64,
}

impl From<rt::ImportPrivateStatesResult> for ImportResult {
    fn from(v: rt::ImportPrivateStatesResult) -> Self {
        Self {
            imported: i64::try_from(v.imported).unwrap_or(i64::MAX),
            skipped: i64::try_from(v.skipped).unwrap_or(i64::MAX),
            overwritten: i64::try_from(v.overwritten).unwrap_or(i64::MAX),
        }
    }
}

impl From<ImportResult> for rt::ImportPrivateStatesResult {
    fn from(v: ImportResult) -> Self {
        Self {
            imported: usize::try_from(v.imported.max(0)).unwrap_or(0),
            skipped: usize::try_from(v.skipped.max(0)).unwrap_or(0),
            overwritten: usize::try_from(v.overwritten.max(0)).unwrap_or(0),
        }
    }
}

impl From<rt::private_state::ImportSigningKeysResult> for ImportResult {
    fn from(v: rt::private_state::ImportSigningKeysResult) -> Self {
        Self {
            imported: i64::try_from(v.imported).unwrap_or(i64::MAX),
            skipped: i64::try_from(v.skipped).unwrap_or(i64::MAX),
            overwritten: i64::try_from(v.overwritten).unwrap_or(i64::MAX),
        }
    }
}

impl From<ImportResult> for rt::private_state::ImportSigningKeysResult {
    fn from(v: ImportResult) -> Self {
        Self {
            imported: usize::try_from(v.imported.max(0)).unwrap_or(0),
            skipped: usize::try_from(v.skipped.max(0)).unwrap_or(0),
            overwritten: usize::try_from(v.overwritten.max(0)).unwrap_or(0),
        }
    }
}

#[napi(object)]
pub struct SetPrivateStateArgs {
    pub private_state_id: String,
    pub state: Buffer,
}

#[napi(object)]
pub struct SetSigningKeyArgs {
    /// Tagged-serialized `ContractAddress`.
    pub address_bytes: Buffer,
    /// Tagged-serialized `SigningKey`.
    pub signing_key_bytes: Buffer,
}

#[napi(object)]
pub struct ImportPrivateStateArgs {
    pub export: PrivateStateExport,
    pub options: ImportOptions,
}

#[napi(object)]
pub struct ImportSigningKeyArgs {
    pub export: SigningKeyExport,
    pub options: ImportOptions,
}

type TsfnSetAddress = ThreadsafeFunction<Buffer, Promise<()>, Buffer, Status, false, true, 0>;
type TsfnSetState = ThreadsafeFunction<
    SetPrivateStateArgs,
    Promise<()>,
    SetPrivateStateArgs,
    Status,
    false,
    true,
    0,
>;
type TsfnGetState =
    ThreadsafeFunction<String, Promise<Option<Buffer>>, String, Status, false, true, 0>;
type TsfnRemoveState = ThreadsafeFunction<String, Promise<()>, String, Status, false, true, 0>;
type TsfnUnit = ThreadsafeFunction<(), Promise<()>, (), Status, false, true, 0>;
type TsfnSetSigningKey =
    ThreadsafeFunction<SetSigningKeyArgs, Promise<()>, SetSigningKeyArgs, Status, false, true, 0>;
type TsfnGetSigningKey =
    ThreadsafeFunction<Buffer, Promise<Option<Buffer>>, Buffer, Status, false, true, 0>;
type TsfnRemoveSigningKey = ThreadsafeFunction<Buffer, Promise<()>, Buffer, Status, false, true, 0>;
type TsfnExportStates = ThreadsafeFunction<
    ExportOptions,
    Promise<PrivateStateExport>,
    ExportOptions,
    Status,
    false,
    true,
    0,
>;
type TsfnImportStates = ThreadsafeFunction<
    ImportPrivateStateArgs,
    Promise<ImportResult>,
    ImportPrivateStateArgs,
    Status,
    false,
    true,
    0,
>;
type TsfnExportSigningKeys = ThreadsafeFunction<
    ExportOptions,
    Promise<SigningKeyExport>,
    ExportOptions,
    Status,
    false,
    true,
    0,
>;
type TsfnImportSigningKeys = ThreadsafeFunction<
    ImportSigningKeyArgs,
    Promise<ImportResult>,
    ImportSigningKeyArgs,
    Status,
    false,
    true,
    0,
>;

#[napi(object)]
pub struct PrivateStateProviderDelegate<'a> {
    pub set_contract_address: Function<'a, Buffer, Promise<()>>,
    pub set: Function<'a, SetPrivateStateArgs, Promise<()>>,
    pub get: Function<'a, String, Promise<Option<Buffer>>>,
    pub remove: Function<'a, String, Promise<()>>,
    pub clear: Function<'a, (), Promise<()>>,
    pub set_signing_key: Function<'a, SetSigningKeyArgs, Promise<()>>,
    pub get_signing_key: Function<'a, Buffer, Promise<Option<Buffer>>>,
    pub remove_signing_key: Function<'a, Buffer, Promise<()>>,
    pub clear_signing_keys: Function<'a, (), Promise<()>>,
    pub export_private_states: Function<'a, ExportOptions, Promise<PrivateStateExport>>,
    pub import_private_states: Function<'a, ImportPrivateStateArgs, Promise<ImportResult>>,
    pub export_signing_keys: Function<'a, ExportOptions, Promise<SigningKeyExport>>,
    pub import_signing_keys: Function<'a, ImportSigningKeyArgs, Promise<ImportResult>>,
}

/// Per-`PrivateStateId` state + per-contract-address signing-key store.
#[napi]
pub struct PrivateStateProvider {
    pub(crate) inner: Arc<dyn rt::private_state::PrivateStateProvider>,
}

#[napi]
impl PrivateStateProvider {
    /// Wrap host-implemented async delegate (one per interface method).
    /// Each callback's signature matches the matching method on the
    /// runtime trait (see `crates/runtime/src/providers/private_state.rs`).
    #[napi(factory)]
    pub fn from_delegate(delegate: PrivateStateProviderDelegate<'_>) -> Result<Self> {
        let mk_addr = |f: Function<'_, Buffer, Promise<()>>| -> Result<Arc<TsfnSetAddress>> {
            Ok(Arc::new(
                f.build_threadsafe_function()
                    .callee_handled::<false>()
                    .weak::<true>()
                    .max_queue_size::<0>()
                    .build()?,
            ))
        };
        let set_contract_address_cb = Arc::new(
            delegate
                .set_contract_address
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let set_cb = Arc::new(
            delegate
                .set
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let get_cb = Arc::new(
            delegate
                .get
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let remove_cb = Arc::new(
            delegate
                .remove
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let clear_cb = Arc::new(
            delegate
                .clear
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let set_signing_key_cb = Arc::new(
            delegate
                .set_signing_key
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let get_signing_key_cb = Arc::new(
            delegate
                .get_signing_key
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let remove_signing_key_cb = Arc::new(
            delegate
                .remove_signing_key
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let clear_signing_keys_cb = Arc::new(
            delegate
                .clear_signing_keys
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let export_states_cb = Arc::new(
            delegate
                .export_private_states
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let import_states_cb = Arc::new(
            delegate
                .import_private_states
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let export_signing_keys_cb = Arc::new(
            delegate
                .export_signing_keys
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let import_signing_keys_cb = Arc::new(
            delegate
                .import_signing_keys
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let _ = mk_addr; // silence unused helper hint
        let adapter = PrivateStateAdapter {
            set_contract_address: set_contract_address_cb,
            set: set_cb,
            get: get_cb,
            remove: remove_cb,
            clear: clear_cb,
            set_signing_key: set_signing_key_cb,
            get_signing_key: get_signing_key_cb,
            remove_signing_key: remove_signing_key_cb,
            clear_signing_keys: clear_signing_keys_cb,
            export_states: export_states_cb,
            import_states: import_states_cb,
            export_signing_keys: export_signing_keys_cb,
            import_signing_keys: import_signing_keys_cb,
        };
        Ok(Self {
            inner: Arc::new(adapter),
        })
    }

    /// Thread-safe `HashMap`-backed in-memory store. Suitable for
    /// tests + short-lived processes; use a host-callback-backed
    /// persistent store for production.
    #[napi(factory)]
    pub fn in_memory() -> Self {
        Self {
            inner: Arc::new(rt::in_memory_private_state::InMemoryPrivateStateProvider::new()),
        }
    }
}

struct PrivateStateAdapter {
    set_contract_address: Arc<TsfnSetAddress>,
    set: Arc<TsfnSetState>,
    get: Arc<TsfnGetState>,
    remove: Arc<TsfnRemoveState>,
    clear: Arc<TsfnUnit>,
    set_signing_key: Arc<TsfnSetSigningKey>,
    get_signing_key: Arc<TsfnGetSigningKey>,
    remove_signing_key: Arc<TsfnRemoveSigningKey>,
    clear_signing_keys: Arc<TsfnUnit>,
    export_states: Arc<TsfnExportStates>,
    import_states: Arc<TsfnImportStates>,
    export_signing_keys: Arc<TsfnExportSigningKeys>,
    import_signing_keys: Arc<TsfnImportSigningKeys>,
}

impl std::fmt::Debug for PrivateStateAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrivateStateAdapter")
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl rt::private_state::PrivateStateProvider for PrivateStateAdapter {
    async fn set_contract_address(&self, address: &ContractAddress) -> RtResult<()> {
        let bytes = rt_ser(address, "ContractAddress")?;
        let promise = self
            .set_contract_address
            .call_async(Buffer::from(bytes))
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.set_contract_address", e))?;
        promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.set_contract_address", e))
    }

    async fn set(&self, private_state_id: &RtPrivateStateId, state: Vec<u8>) -> RtResult<()> {
        let payload = SetPrivateStateArgs {
            private_state_id: private_state_id.0.clone(),
            state: Buffer::from(state),
        };
        let promise = self
            .set
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.set", e))?;
        promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.set", e))
    }

    async fn get(&self, private_state_id: &RtPrivateStateId) -> RtResult<Option<Vec<u8>>> {
        let promise = self
            .get
            .call_async(private_state_id.0.clone())
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.get", e))?;
        let res = promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.get", e))?;
        Ok(res.map(|b| b.to_vec()))
    }

    async fn remove(&self, private_state_id: &RtPrivateStateId) -> RtResult<()> {
        let promise = self
            .remove
            .call_async(private_state_id.0.clone())
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.remove", e))?;
        promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.remove", e))
    }

    async fn clear(&self) -> RtResult<()> {
        let promise = self
            .clear
            .call_async(())
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.clear", e))?;
        promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.clear", e))
    }

    async fn set_signing_key(
        &self,
        address: &ContractAddress,
        signing_key: SigningKey,
    ) -> RtResult<()> {
        let payload = SetSigningKeyArgs {
            address_bytes: Buffer::from(rt_ser(address, "ContractAddress")?),
            signing_key_bytes: Buffer::from(rt_ser(&signing_key, "SigningKey")?),
        };
        let promise = self
            .set_signing_key
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.set_signing_key", e))?;
        promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.set_signing_key", e))
    }

    async fn get_signing_key(&self, address: &ContractAddress) -> RtResult<Option<SigningKey>> {
        let bytes = rt_ser(address, "ContractAddress")?;
        let promise = self
            .get_signing_key
            .call_async(Buffer::from(bytes))
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.get_signing_key", e))?;
        let res = promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.get_signing_key", e))?;
        match res {
            None => Ok(None),
            Some(b) => Ok(Some(rt_de::<SigningKey>(b.as_ref(), "SigningKey")?)),
        }
    }

    async fn remove_signing_key(&self, address: &ContractAddress) -> RtResult<()> {
        let bytes = rt_ser(address, "ContractAddress")?;
        let promise = self
            .remove_signing_key
            .call_async(Buffer::from(bytes))
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.remove_signing_key", e))?;
        promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.remove_signing_key", e))
    }

    async fn clear_signing_keys(&self) -> RtResult<()> {
        let promise = self
            .clear_signing_keys
            .call_async(())
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.clear_signing_keys", e))?;
        promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.clear_signing_keys", e))
    }

    async fn export_private_states(
        &self,
        options: &rt::ExportPrivateStatesOptions,
    ) -> RtResult<rt::PrivateStateExport> {
        let promise = self
            .export_states
            .call_async(ExportOptions::from(options))
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.export_private_states", e))?;
        let exp = promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.export_private_states", e))?;
        Ok(exp.into())
    }

    async fn import_private_states(
        &self,
        export: &rt::PrivateStateExport,
        options: &rt::ImportPrivateStatesOptions,
    ) -> RtResult<rt::ImportPrivateStatesResult> {
        let payload = ImportPrivateStateArgs {
            export: PrivateStateExport::from(export.clone()),
            options: ImportOptions::from(options),
        };
        let promise = self
            .import_states
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.import_private_states", e))?;
        let res = promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.import_private_states", e))?;
        Ok(res.into())
    }

    async fn export_signing_keys(
        &self,
        options: &rt::private_state::ExportSigningKeysOptions,
    ) -> RtResult<rt::SigningKeyExport> {
        let promise = self
            .export_signing_keys
            .call_async(ExportOptions::from(options))
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.export_signing_keys", e))?;
        let exp = promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.export_signing_keys", e))?;
        Ok(exp.into())
    }

    async fn import_signing_keys(
        &self,
        export: &rt::SigningKeyExport,
        options: &rt::private_state::ImportSigningKeysOptions,
    ) -> RtResult<rt::private_state::ImportSigningKeysResult> {
        let payload = ImportSigningKeyArgs {
            export: SigningKeyExport::from(export.clone()),
            options: ImportOptions::from(options),
        };
        let promise = self
            .import_signing_keys
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.import_signing_keys", e))?;
        let res = promise
            .await
            .map_err(|e| rt_provider_err("PrivateStateProvider.import_signing_keys", e))?;
        Ok(res.into())
    }
}

// ============================================================================
// PublicDataProvider — host-implemented PublicDataProvider.
//
// Eight async query / watch methods. The two stream methods at the
// bottom of the trait are not exposed to the host (matching UniFFI):
// hosts that want streams use the typed indexer subscription Objects
// from `@moonproof/native-indexer`.
//
// Wire shape: ContractAddress + ContractState ride as tagged-serialize
// Buffers; ContractStateQueryAt rides as Option<JSON String>;
// FinalizedTxData rides as JSON String (host stringifies); each
// UnshieldedBalance is a typed record with `balance` as decimal string
// + `tokenTypeHex` as hex.
// ============================================================================

/// Single unshielded-balance entry on the FFI wire. `balance` is a
/// decimal string because u128 doesn't fit in JS numbers;
/// `token_type_hex` is the lowercase 64-char hex of the 32-byte token
/// type tag.
#[napi(object)]
#[derive(Clone)]
pub struct UnshieldedBalanceEntry {
    pub balance: String,
    pub token_type_hex: String,
}

impl From<&RtUnshieldedBalance> for UnshieldedBalanceEntry {
    fn from(v: &RtUnshieldedBalance) -> Self {
        Self {
            balance: v.balance.to_string(),
            token_type_hex: hex::encode(v.token_type),
        }
    }
}

fn balances_from_ffi(v: Vec<UnshieldedBalanceEntry>) -> RtResult<RtUnshieldedBalances> {
    v.into_iter()
        .map(|e| {
            let balance = e.balance.parse::<u128>().map_err(|err| {
                rt_provider_err(
                    "PublicDataProvider",
                    format!("UnshieldedBalance.balance `{}`: {err}", e.balance),
                )
            })?;
            let bytes = hex::decode(&e.token_type_hex).map_err(|err| {
                rt_provider_err(
                    "PublicDataProvider",
                    format!("UnshieldedBalance.token_type_hex: {err}"),
                )
            })?;
            let token_type = <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| {
                rt_provider_err(
                    "PublicDataProvider",
                    format!(
                        "UnshieldedBalance.token_type_hex: expected 32 bytes, got {}",
                        bytes.len()
                    ),
                )
            })?;
            Ok(RtUnshieldedBalance {
                balance,
                token_type,
            })
        })
        .collect()
}

/// Wire shape returned from `query_zswap_and_contract_state`. The
/// zswap chain state + ledger parameters ride as tagged-serialize
/// bytes; the contract state rides as tagged-serialize bytes too.
#[napi(object)]
pub struct ZSwapAndContractState {
    pub zswap_chain_state_bytes: Buffer,
    pub contract_state_bytes: Buffer,
    pub ledger_parameters_bytes: Buffer,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ContractStateQueryAtJson {
    BlockHeight { height: u64 },
    BlockHash { hash: String },
}

fn query_at_to_json(at: Option<&RtContractStateQueryAt>) -> RtResult<Option<String>> {
    let Some(at) = at else { return Ok(None) };
    let dto = match at {
        RtContractStateQueryAt::BlockHeight(h) => {
            ContractStateQueryAtJson::BlockHeight { height: *h }
        }
        RtContractStateQueryAt::BlockHash(h) => {
            ContractStateQueryAtJson::BlockHash { hash: h.0.clone() }
        }
    };
    serde_json::to_string(&dto)
        .map(Some)
        .map_err(|e| rt_provider_err("PublicDataProvider.contract_state_query_at", e))
}

#[derive(Serialize, Deserialize)]
struct UnshieldedUtxoJson {
    /// Tagged-serialized `ContractAddress` as lowercase hex.
    owner_hex: String,
    intent_hash_hex: String,
    token_type_hex: String,
    /// Decimal string (u128).
    value: String,
}

#[derive(Serialize, Deserialize)]
struct UnshieldedUtxosJson {
    created: Vec<UnshieldedUtxoJson>,
    spent: Vec<UnshieldedUtxoJson>,
}

#[derive(Serialize, Deserialize)]
struct FeesJson {
    paid_fees: String,
    estimated_fees: String,
}

#[derive(Serialize, Deserialize)]
struct FinalizedTxDataJson {
    tx_id: String,
    identifiers: Vec<String>,
    tx_hash: String,
    block_hash: String,
    block_height: u64,
    block_timestamp_ms: i64,
    block_author: Option<String>,
    indexer_id: i64,
    protocol_version: u64,
    /// "FailEntirely" / "FailFallible" / "SucceedEntirely".
    status: String,
    /// Map from segment id (decimal string of u16) to "Success" / "Fail".
    segment_status_map: Option<std::collections::BTreeMap<String, String>>,
    fees: FeesJson,
    unshielded: UnshieldedUtxosJson,
    /// Tagged-serialize wire bytes, as a hex string.
    tx_bytes_hex: String,
}

fn finalized_from_json(s: &str) -> RtResult<RtFinalizedTxData> {
    use std::collections::BTreeMap;
    let dto: FinalizedTxDataJson = serde_json::from_str(s)
        .map_err(|e| rt_provider_err("PublicDataProvider.finalized_from_json", e))?;
    let status = match dto.status.as_str() {
        "FailEntirely" => RtTxStatus::FailEntirely,
        "FailFallible" => RtTxStatus::FailFallible,
        "SucceedEntirely" => RtTxStatus::SucceedEntirely,
        other => {
            return Err(rt_provider_err(
                "PublicDataProvider",
                format!("FinalizedTxData.status: unknown `{other}`"),
            ))
        }
    };
    let segment_status_map = match dto.segment_status_map {
        None => None,
        Some(m) => {
            let mut out: BTreeMap<u16, RtSegmentStatus> = BTreeMap::new();
            for (k, v) in m {
                let id = k.parse::<u16>().map_err(|e| {
                    rt_provider_err(
                        "PublicDataProvider",
                        format!("FinalizedTxData.segment_status_map: bad u16 `{k}`: {e}"),
                    )
                })?;
                let status = match v.as_str() {
                    "Success" => RtSegmentStatus::Success,
                    "Fail" => RtSegmentStatus::Fail,
                    other => {
                        return Err(rt_provider_err(
                            "PublicDataProvider",
                            format!("FinalizedTxData.segment_status_map: unknown `{other}`"),
                        ))
                    }
                };
                out.insert(id, status);
            }
            Some(out)
        }
    };
    let unshielded = moonproof_runtime::types::UnshieldedUtxos {
        created: dto
            .unshielded
            .created
            .into_iter()
            .map(decode_utxo_json)
            .collect::<RtResult<Vec<_>>>()?,
        spent: dto
            .unshielded
            .spent
            .into_iter()
            .map(decode_utxo_json)
            .collect::<RtResult<Vec<_>>>()?,
    };
    let tx_bytes = hex::decode(&dto.tx_bytes_hex)
        .map_err(|e| rt_provider_err("PublicDataProvider.tx_bytes_hex", e))?;
    Ok(RtFinalizedTxData {
        tx_id: RtTransactionId(dto.tx_id),
        identifiers: dto.identifiers.into_iter().map(RtTransactionId).collect(),
        tx_hash: RtTransactionHash(dto.tx_hash),
        block_hash: RtBlockHash(dto.block_hash),
        block_height: dto.block_height,
        block_timestamp_ms: dto.block_timestamp_ms,
        block_author: dto.block_author,
        indexer_id: dto.indexer_id,
        protocol_version: moonproof_wallet::ProtocolVersion(dto.protocol_version),
        status,
        segment_status_map,
        fees: moonproof_runtime::types::Fees {
            paid_fees: dto.fees.paid_fees,
            estimated_fees: dto.fees.estimated_fees,
        },
        unshielded,
        tx_bytes,
    })
}

fn decode_utxo_json(u: UnshieldedUtxoJson) -> RtResult<moonproof_runtime::types::UnshieldedUtxo> {
    let owner_bytes = hex::decode(&u.owner_hex)
        .map_err(|e| rt_provider_err("PublicDataProvider.unshielded.owner_hex", e))?;
    let owner: ContractAddress = rt_de(&owner_bytes, "ContractAddress")?;
    let intent_bytes = hex::decode(&u.intent_hash_hex)
        .map_err(|e| rt_provider_err("PublicDataProvider.unshielded.intent_hash_hex", e))?;
    let intent_hash = <[u8; 32]>::try_from(intent_bytes.as_slice()).map_err(|_| {
        rt_provider_err(
            "PublicDataProvider",
            format!(
                "UnshieldedUtxo.intent_hash_hex: expected 32 bytes, got {}",
                intent_bytes.len()
            ),
        )
    })?;
    let token_bytes = hex::decode(&u.token_type_hex)
        .map_err(|e| rt_provider_err("PublicDataProvider.unshielded.token_type_hex", e))?;
    let token_type = <[u8; 32]>::try_from(token_bytes.as_slice()).map_err(|_| {
        rt_provider_err(
            "PublicDataProvider",
            format!(
                "UnshieldedUtxo.token_type_hex: expected 32 bytes, got {}",
                token_bytes.len()
            ),
        )
    })?;
    let value = u
        .value
        .parse::<u128>()
        .map_err(|e| rt_provider_err("PublicDataProvider.unshielded.value", e))?;
    Ok(moonproof_runtime::types::UnshieldedUtxo {
        owner,
        intent_hash,
        token_type,
        value,
    })
}

#[napi(object)]
pub struct QueryAddressArgs {
    /// Tagged-serialized `ContractAddress`.
    pub address_bytes: Buffer,
    /// JSON-encoded `ContractStateQueryAt` (`{kind:"blockHeight", height}` or
    /// `{kind:"blockHash", hash}`). `null` queries the latest state.
    pub at_json: Option<String>,
}

#[napi(object)]
pub struct QueryUnshieldedBalancesResult {
    pub balances: Vec<UnshieldedBalanceEntry>,
}

type TsfnQueryContractState = ThreadsafeFunction<
    QueryAddressArgs,
    Promise<Option<Buffer>>,
    QueryAddressArgs,
    Status,
    false,
    true,
    0,
>;
type TsfnQueryZSwapAndContractState = ThreadsafeFunction<
    QueryAddressArgs,
    Promise<Option<ZSwapAndContractState>>,
    QueryAddressArgs,
    Status,
    false,
    true,
    0,
>;
type TsfnQueryDeployContractState =
    ThreadsafeFunction<Buffer, Promise<Option<Buffer>>, Buffer, Status, false, true, 0>;
type TsfnQueryUnshieldedBalances = ThreadsafeFunction<
    QueryAddressArgs,
    Promise<Option<QueryUnshieldedBalancesResult>>,
    QueryAddressArgs,
    Status,
    false,
    true,
    0,
>;
type TsfnWatchAddress = ThreadsafeFunction<Buffer, Promise<String>, Buffer, Status, false, true, 0>;
type TsfnWatchTxId = ThreadsafeFunction<String, Promise<String>, String, Status, false, true, 0>;
type TsfnWatchAddressBuf =
    ThreadsafeFunction<Buffer, Promise<Buffer>, Buffer, Status, false, true, 0>;
type TsfnWatchAddressBalances = ThreadsafeFunction<
    Buffer,
    Promise<QueryUnshieldedBalancesResult>,
    Buffer,
    Status,
    false,
    true,
    0,
>;

#[napi(object)]
pub struct PublicDataProviderDelegate<'a> {
    pub query_contract_state: Function<'a, QueryAddressArgs, Promise<Option<Buffer>>>,
    pub query_zswap_and_contract_state:
        Function<'a, QueryAddressArgs, Promise<Option<ZSwapAndContractState>>>,
    pub query_deploy_contract_state: Function<'a, Buffer, Promise<Option<Buffer>>>,
    pub query_unshielded_balances:
        Function<'a, QueryAddressArgs, Promise<Option<QueryUnshieldedBalancesResult>>>,
    /// Returns a JSON-encoded `FinalizedTxData`. See `finalizedTxDataJson`
    /// shape in the README.
    pub watch_for_deploy_tx_data: Function<'a, Buffer, Promise<String>>,
    /// Tx id is `TransactionId.value`. Returns JSON-encoded `FinalizedTxData`.
    pub watch_for_tx_data: Function<'a, String, Promise<String>>,
    pub watch_for_contract_state: Function<'a, Buffer, Promise<Buffer>>,
    pub watch_for_unshielded_balances: Function<'a, Buffer, Promise<QueryUnshieldedBalancesResult>>,
}

/// Public-data provider — read-only chain queries + watch helpers.
#[napi]
pub struct PublicDataProvider {
    pub(crate) inner: Arc<dyn rt::public_data::PublicDataProvider>,
}

#[napi]
impl PublicDataProvider {
    /// Wrap host-implemented async delegate (one per interface method).
    /// The two stream methods on the runtime trait
    /// (`contract_state_stream` / `unshielded_balances_stream`) are
    /// not exposed — hosts that need streams use the typed indexer
    /// subscription Objects from `@moonproof/native-indexer`.
    #[napi(factory)]
    pub fn from_delegate(delegate: PublicDataProviderDelegate<'_>) -> Result<Self> {
        let query_contract_state_cb = Arc::new(
            delegate
                .query_contract_state
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let query_zswap_and_contract_state_cb = Arc::new(
            delegate
                .query_zswap_and_contract_state
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let query_deploy_contract_state_cb = Arc::new(
            delegate
                .query_deploy_contract_state
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let query_unshielded_balances_cb = Arc::new(
            delegate
                .query_unshielded_balances
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let watch_for_deploy_tx_data_cb = Arc::new(
            delegate
                .watch_for_deploy_tx_data
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let watch_for_tx_data_cb = Arc::new(
            delegate
                .watch_for_tx_data
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let watch_for_contract_state_cb = Arc::new(
            delegate
                .watch_for_contract_state
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let watch_for_unshielded_balances_cb = Arc::new(
            delegate
                .watch_for_unshielded_balances
                .build_threadsafe_function()
                .callee_handled::<false>()
                .weak::<true>()
                .max_queue_size::<0>()
                .build()?,
        );
        let adapter = PublicDataAdapter {
            query_contract_state: query_contract_state_cb,
            query_zswap_and_contract_state: query_zswap_and_contract_state_cb,
            query_deploy_contract_state: query_deploy_contract_state_cb,
            query_unshielded_balances: query_unshielded_balances_cb,
            watch_for_deploy_tx_data: watch_for_deploy_tx_data_cb,
            watch_for_tx_data: watch_for_tx_data_cb,
            watch_for_contract_state: watch_for_contract_state_cb,
            watch_for_unshielded_balances: watch_for_unshielded_balances_cb,
        };
        Ok(Self {
            inner: Arc::new(adapter),
        })
    }

    /// Midnight-indexer-backed provider. `base_url` is `http://host:port`
    /// (auto-suffixed with `/api/v4/graphql`) or a full GraphQL URL.
    #[napi(factory)]
    pub fn indexer(base_url: String) -> Result<Self> {
        let provider = rt::indexer_public_data::IndexerPublicDataProvider::new(&base_url)
            .map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(provider),
        })
    }

    /// Indexer-backed provider with overridden `watch_for_*` poll
    /// interval. Default is one second; tests typically tighten this.
    #[napi(factory)]
    pub fn indexer_with_poll_interval_ms(base_url: String, interval_ms: i64) -> Result<Self> {
        let interval = u64::try_from(interval_ms.max(0)).unwrap_or(0);
        let provider = rt::indexer_public_data::IndexerPublicDataProvider::new(&base_url)
            .map_err(|e| Error::from_reason(e.to_string()))?
            .with_poll_interval(std::time::Duration::from_millis(interval));
        Ok(Self {
            inner: Arc::new(provider),
        })
    }
}

struct PublicDataAdapter {
    query_contract_state: Arc<TsfnQueryContractState>,
    query_zswap_and_contract_state: Arc<TsfnQueryZSwapAndContractState>,
    query_deploy_contract_state: Arc<TsfnQueryDeployContractState>,
    query_unshielded_balances: Arc<TsfnQueryUnshieldedBalances>,
    watch_for_deploy_tx_data: Arc<TsfnWatchAddress>,
    watch_for_tx_data: Arc<TsfnWatchTxId>,
    watch_for_contract_state: Arc<TsfnWatchAddressBuf>,
    watch_for_unshielded_balances: Arc<TsfnWatchAddressBalances>,
}

impl std::fmt::Debug for PublicDataAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PublicDataAdapter")
            .finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl rt::public_data::PublicDataProvider for PublicDataAdapter {
    async fn query_contract_state(
        &self,
        address: &ContractAddress,
        at: Option<RtContractStateQueryAt>,
    ) -> RtResult<Option<ContractState<InMemoryDB>>> {
        let payload = QueryAddressArgs {
            address_bytes: Buffer::from(rt_ser(address, "ContractAddress")?),
            at_json: query_at_to_json(at.as_ref())?,
        };
        let promise = self
            .query_contract_state
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.query_contract_state", e))?;
        let res = promise
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.query_contract_state", e))?;
        match res {
            None => Ok(None),
            Some(b) => Ok(Some(rt_de::<ContractState<InMemoryDB>>(
                b.as_ref(),
                "ContractState",
            )?)),
        }
    }

    async fn query_zswap_and_contract_state(
        &self,
        address: &ContractAddress,
        at: Option<RtContractStateQueryAt>,
    ) -> RtResult<Option<RtZSwapAndContractState>> {
        let payload = QueryAddressArgs {
            address_bytes: Buffer::from(rt_ser(address, "ContractAddress")?),
            at_json: query_at_to_json(at.as_ref())?,
        };
        let promise = self
            .query_zswap_and_contract_state
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.query_zswap_and_contract_state", e))?;
        let res = promise
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.query_zswap_and_contract_state", e))?;
        match res {
            None => Ok(None),
            Some(s) => Ok(Some(RtZSwapAndContractState {
                zswap_chain_state_bytes: s.zswap_chain_state_bytes.to_vec(),
                contract_state: rt_de::<ContractState<InMemoryDB>>(
                    s.contract_state_bytes.as_ref(),
                    "ContractState",
                )?,
                ledger_parameters_bytes: s.ledger_parameters_bytes.to_vec(),
            })),
        }
    }

    async fn query_deploy_contract_state(
        &self,
        address: &ContractAddress,
    ) -> RtResult<Option<ContractState<InMemoryDB>>> {
        let bytes = rt_ser(address, "ContractAddress")?;
        let promise = self
            .query_deploy_contract_state
            .call_async(Buffer::from(bytes))
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.query_deploy_contract_state", e))?;
        let res = promise
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.query_deploy_contract_state", e))?;
        match res {
            None => Ok(None),
            Some(b) => Ok(Some(rt_de::<ContractState<InMemoryDB>>(
                b.as_ref(),
                "ContractState",
            )?)),
        }
    }

    async fn query_unshielded_balances(
        &self,
        address: &ContractAddress,
        at: Option<RtContractStateQueryAt>,
    ) -> RtResult<Option<RtUnshieldedBalances>> {
        let payload = QueryAddressArgs {
            address_bytes: Buffer::from(rt_ser(address, "ContractAddress")?),
            at_json: query_at_to_json(at.as_ref())?,
        };
        let promise = self
            .query_unshielded_balances
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.query_unshielded_balances", e))?;
        let res = promise
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.query_unshielded_balances", e))?;
        match res {
            None => Ok(None),
            Some(r) => Ok(Some(balances_from_ffi(r.balances)?)),
        }
    }

    async fn watch_for_deploy_tx_data(
        &self,
        address: &ContractAddress,
    ) -> RtResult<RtFinalizedTxData> {
        let bytes = rt_ser(address, "ContractAddress")?;
        let promise = self
            .watch_for_deploy_tx_data
            .call_async(Buffer::from(bytes))
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.watch_for_deploy_tx_data", e))?;
        let json = promise
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.watch_for_deploy_tx_data", e))?;
        finalized_from_json(&json)
    }

    async fn watch_for_tx_data(&self, tx_id: &RtTransactionId) -> RtResult<RtFinalizedTxData> {
        let promise = self
            .watch_for_tx_data
            .call_async(tx_id.0.clone())
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.watch_for_tx_data", e))?;
        let json = promise
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.watch_for_tx_data", e))?;
        finalized_from_json(&json)
    }

    async fn watch_for_contract_state(
        &self,
        address: &ContractAddress,
    ) -> RtResult<ContractState<InMemoryDB>> {
        let bytes = rt_ser(address, "ContractAddress")?;
        let promise = self
            .watch_for_contract_state
            .call_async(Buffer::from(bytes))
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.watch_for_contract_state", e))?;
        let buf = promise
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.watch_for_contract_state", e))?;
        rt_de::<ContractState<InMemoryDB>>(buf.as_ref(), "ContractState")
    }

    async fn watch_for_unshielded_balances(
        &self,
        address: &ContractAddress,
    ) -> RtResult<RtUnshieldedBalances> {
        let bytes = rt_ser(address, "ContractAddress")?;
        let promise = self
            .watch_for_unshielded_balances
            .call_async(Buffer::from(bytes))
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.watch_for_unshielded_balances", e))?;
        let res = promise
            .await
            .map_err(|e| rt_provider_err("PublicDataProvider.watch_for_unshielded_balances", e))?;
        balances_from_ffi(res.balances)
    }

    async fn contract_state_stream(
        &self,
        _address: &ContractAddress,
        _start: moonproof_runtime::ContractStateStreamStart,
    ) -> RtResult<rt::public_data::PublicDataStream<ContractState<InMemoryDB>>> {
        Err(rt_provider_err(
            "PublicDataProvider.contract_state_stream",
            "not exposed via NAPI; use the indexer subscription Objects from \
             @moonproof/native-indexer and apply contract-state transitions \
             client-side",
        ))
    }

    async fn unshielded_balances_stream(
        &self,
        _address: &ContractAddress,
        _start: moonproof_runtime::ContractStateStreamStart,
    ) -> RtResult<rt::public_data::PublicDataStream<RtUnshieldedBalances>> {
        Err(rt_provider_err(
            "PublicDataProvider.unshielded_balances_stream",
            "not exposed via NAPI; poll query_unshielded_balances on a \
             host-controlled timer",
        ))
    }
}

// ============================================================================
// _unused — silence false-positive dead-code warnings on enum variants
// the compiler doesn't see used through trait dispatch.
// ============================================================================

#[allow(dead_code)]
fn _silence_unused(
    _: RtBlockHash,
    _: RtTransactionHash,
    _: RtTxStatus,
    _: RtSegmentStatus,
    _: RtFinalizedTxData,
    _: RtPrivateStateId,
) {
}
