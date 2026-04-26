//! Host-callback adapters — JS callbacks that implement the runtime's
//! provider traits.
//!
//! Mirrors `crates/ffi-uniffi/src/runtime_providers.rs`'s callback
//! interfaces, adapted for NAPI-RS via `ThreadsafeFunction`. Hosts
//! construct JS-side classes that implement the per-provider method
//! callbacks; this module wraps them as `Arc<dyn TraitName>`-shaped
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

use moonproof_runtime::{ContractRuntimeError, Result as RtResult};
use moonproof_runtime::providers as rt;
use moonproof_runtime::types::{
    BlockHash, CircuitId as RtCircuitId, FinalizedTxData,
    PrivateStateId as RtPrivateStateId, ProverKey as RtProverKey, SegmentStatus,
    TransactionHash, TransactionId as RtTransactionId, TxStatus, VerifierKey as RtVerifierKey,
    Zkir as RtZkir,
};
use moonproof_runtime_ir_driver::IrDriverError;
use moonproof_runtime_ir_driver::witnesses::{WitnessResult, Witnesses as RtWitnesses};
use napi::bindgen_prelude::*;
use napi::threadsafe_function::ThreadsafeFunction;
use napi_derive::napi;
use serde_json::Value as JsonValue;

// ============================================================================
// Witnesses
// ============================================================================

/// JS-side witness invocation result.
#[napi(object)]
pub struct WitnessInvocation {
    /// JSON-encoded value the circuit observes.
    pub observed_json: String,
    /// JSON-encoded next private state.
    pub next_private_state_json: String,
}

#[napi(object)]
pub struct WitnessInvokeArgs {
    pub witness_name: String,
    pub args_json: String,
    pub private_state_json: String,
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
pub struct JsWitnesses {
    invoke_cb: Arc<TsfnInvoke>,
}

#[napi]
impl JsWitnesses {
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

impl JsWitnesses {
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
        args: &JsonValue,
        private_state: &JsonValue,
    ) -> moonproof_runtime_ir_driver::Result<WitnessResult> {
        let cb = Arc::clone(&self.invoke);
        let payload = WitnessInvokeArgs {
            witness_name: witness_name.to_string(),
            args_json: args.to_string(),
            private_state_json: private_state.to_string(),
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
        let observed: JsonValue = serde_json::from_str(&result.observed_json)
            .map_err(|e| IrDriverError::Witness(format!("observed_json parse: {e}")))?;
        let next_private_state: JsonValue =
            serde_json::from_str(&result.next_private_state_json)
                .map_err(|e| IrDriverError::Witness(format!("next_private_state_json parse: {e}")))?;
        Ok(WitnessResult {
            observed,
            next_private_state,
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
// JsProofProvider
// ============================================================================

#[napi(object)]
pub struct ProveTxArgs {
    pub unproven_tx_bytes: Buffer,
    pub timeout_ms: Option<i64>,
}

type TsfnProveTx = ThreadsafeFunction<
    ProveTxArgs,
    Promise<Buffer>,
    ProveTxArgs,
    Status,
    false,
    true,
    0,
>;

/// Host-implemented [`rt::proof::ProofProvider`].
#[napi]
pub struct JsProofProvider {
    prove_tx_cb: Arc<TsfnProveTx>,
}

#[napi]
impl JsProofProvider {
    #[napi(constructor)]
    pub fn new(prove_tx: Function<'_, ProveTxArgs, Promise<Buffer>>) -> Result<Self> {
        Ok(Self {
            prove_tx_cb: Arc::new(
                prove_tx
                    .build_threadsafe_function()
                    .callee_handled::<false>()
                    .weak::<true>()
                    .max_queue_size::<0>()
                    .build()?,
            ),
        })
    }
}

impl JsProofProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::proof::ProofProvider> {
        Arc::new(JsProofAdapter {
            cb: Arc::clone(&self.prove_tx_cb),
        })
    }
}

struct JsProofAdapter {
    cb: Arc<TsfnProveTx>,
}

impl std::fmt::Debug for JsProofAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsProofAdapter").finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl rt::proof::ProofProvider for JsProofAdapter {
    async fn prove_tx(
        &self,
        unproven_tx_bytes: Vec<u8>,
        config: &rt::proof::ProveTxConfig,
    ) -> RtResult<Vec<u8>> {
        let payload = ProveTxArgs {
            unproven_tx_bytes: Buffer::from(unproven_tx_bytes),
            timeout_ms: config.timeout_ms.map(|v| v as i64),
        };
        let promise = self
            .cb
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("ProofProvider.prove_tx", e))?;
        let buf = promise
            .await
            .map_err(|e| rt_provider_err("ProofProvider.prove_tx", e))?;
        Ok(buf.to_vec())
    }
}

// ============================================================================
// JsWalletProvider
// ============================================================================

#[napi(object)]
pub struct BalanceTxArgs {
    pub unbound_tx_bytes: Buffer,
    pub ttl_ms: Option<i64>,
}

type TsfnBalanceTx = ThreadsafeFunction<
    BalanceTxArgs,
    Promise<Buffer>,
    BalanceTxArgs,
    Status,
    false,
    true,
    0,
>;

#[napi]
pub struct JsWalletProvider {
    balance_tx_cb: Arc<TsfnBalanceTx>,
    /// 32-byte coin public key (cached at construction).
    coin_pk: [u8; 32],
    /// 32-byte encryption public key.
    enc_pk: [u8; 32],
}

#[napi]
impl JsWalletProvider {
    #[napi(constructor)]
    pub fn new(
        coin_public_key: Buffer,
        encryption_public_key: Buffer,
        balance_tx: Function<'_, BalanceTxArgs, Promise<Buffer>>,
    ) -> Result<Self> {
        let coin_pk = <[u8; 32]>::try_from(&coin_public_key[..])
            .map_err(|_| Error::from_reason("coin_public_key: expected 32 bytes"))?;
        let enc_pk = <[u8; 32]>::try_from(&encryption_public_key[..])
            .map_err(|_| Error::from_reason("encryption_public_key: expected 32 bytes"))?;
        Ok(Self {
            balance_tx_cb: Arc::new(
                balance_tx
                    .build_threadsafe_function()
                    .callee_handled::<false>()
                    .weak::<true>()
                    .max_queue_size::<0>()
                    .build()?,
            ),
            coin_pk,
            enc_pk,
        })
    }
}

impl JsWalletProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::wallet::WalletProvider> {
        Arc::new(JsWalletAdapter {
            cb: Arc::clone(&self.balance_tx_cb),
            coin_pk: self.coin_pk,
            enc_pk: self.enc_pk,
        })
    }
}

struct JsWalletAdapter {
    cb: Arc<TsfnBalanceTx>,
    coin_pk: [u8; 32],
    enc_pk: [u8; 32],
}

impl std::fmt::Debug for JsWalletAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsWalletAdapter").finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl rt::wallet::WalletProvider for JsWalletAdapter {
    async fn balance_tx(&self, unbound_tx_bytes: Vec<u8>, ttl_ms: Option<i64>) -> RtResult<Vec<u8>> {
        let payload = BalanceTxArgs {
            unbound_tx_bytes: Buffer::from(unbound_tx_bytes),
            ttl_ms,
        };
        let promise = self
            .cb
            .call_async(payload)
            .await
            .map_err(|e| rt_provider_err("WalletProvider.balance_tx", e))?;
        let buf = promise
            .await
            .map_err(|e| rt_provider_err("WalletProvider.balance_tx", e))?;
        Ok(buf.to_vec())
    }

    fn coin_public_key(&self) -> moonproof_runtime::types::CoinPublicKey {
        moonproof_runtime::types::CoinPublicKey(self.coin_pk)
    }

    fn encryption_public_key(&self) -> moonproof_runtime::types::EncPublicKey {
        moonproof_runtime::types::EncPublicKey(self.enc_pk)
    }
}

// ============================================================================
// JsMidnightProvider
// ============================================================================

type TsfnSubmitTx = ThreadsafeFunction<
    Buffer,
    Promise<String>,
    Buffer,
    Status,
    false,
    true,
    0,
>;

#[napi]
pub struct JsMidnightProvider {
    submit_tx_cb: Arc<TsfnSubmitTx>,
}

#[napi]
impl JsMidnightProvider {
    #[napi(constructor)]
    pub fn new(submit_tx: Function<'_, Buffer, Promise<String>>) -> Result<Self> {
        Ok(Self {
            submit_tx_cb: Arc::new(
                submit_tx
                    .build_threadsafe_function()
                    .callee_handled::<false>()
                    .weak::<true>()
                    .max_queue_size::<0>()
                    .build()?,
            ),
        })
    }
}

impl JsMidnightProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::midnight::MidnightProvider> {
        Arc::new(JsMidnightAdapter {
            cb: Arc::clone(&self.submit_tx_cb),
        })
    }
}

struct JsMidnightAdapter {
    cb: Arc<TsfnSubmitTx>,
}

impl std::fmt::Debug for JsMidnightAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsMidnightAdapter").finish_non_exhaustive()
    }
}

#[async_trait::async_trait]
impl rt::midnight::MidnightProvider for JsMidnightAdapter {
    async fn submit_tx(&self, finalized_tx_bytes: Vec<u8>) -> RtResult<RtTransactionId> {
        let buf = Buffer::from(finalized_tx_bytes);
        let promise = self
            .cb
            .call_async(buf)
            .await
            .map_err(|e| rt_provider_err("MidnightProvider.submit_tx", e))?;
        let tx_id_str = promise
            .await
            .map_err(|e| rt_provider_err("MidnightProvider.submit_tx", e))?;
        Ok(RtTransactionId(tx_id_str))
    }
}

// ============================================================================
// JsZkConfigProvider
// ============================================================================

type TsfnGetBuf =
    ThreadsafeFunction<String, Promise<Buffer>, String, Status, false, true, 0>;

#[napi]
pub struct JsZkConfigProvider {
    get_zkir_cb: Arc<TsfnGetBuf>,
    get_prover_key_cb: Arc<TsfnGetBuf>,
    get_verifier_key_cb: Arc<TsfnGetBuf>,
}

#[napi]
impl JsZkConfigProvider {
    /// Construct from three async callbacks, one per artefact:
    /// `get_zkir(circuit_id) -> Promise<Buffer>`,
    /// `get_prover_key(circuit_id) -> Promise<Buffer>`,
    /// `get_verifier_key(circuit_id) -> Promise<Buffer>`.
    #[napi(constructor)]
    pub fn new(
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
        Ok(Self {
            get_zkir_cb: mk(get_zkir)?,
            get_prover_key_cb: mk(get_prover_key)?,
            get_verifier_key_cb: mk(get_verifier_key)?,
        })
    }
}

impl JsZkConfigProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::zk_config::ZkConfigProvider> {
        Arc::new(JsZkConfigAdapter {
            zkir: Arc::clone(&self.get_zkir_cb),
            prover: Arc::clone(&self.get_prover_key_cb),
            verifier: Arc::clone(&self.get_verifier_key_cb),
        })
    }
}

struct JsZkConfigAdapter {
    zkir: Arc<TsfnGetBuf>,
    prover: Arc<TsfnGetBuf>,
    verifier: Arc<TsfnGetBuf>,
}

impl std::fmt::Debug for JsZkConfigAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsZkConfigAdapter").finish_non_exhaustive()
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
impl rt::zk_config::ZkConfigProvider for JsZkConfigAdapter {
    async fn get_zkir(&self, circuit_id: &RtCircuitId) -> RtResult<RtZkir> {
        let bytes = fetch_buf(&self.zkir, circuit_id.as_str().to_string(), "ZkConfigProvider.get_zkir").await?;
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
// JsLoggerProvider
// ============================================================================

#[napi(object)]
pub struct LogEvent {
    /// Level name: "Trace" / "Debug" / "Info" / "Warn" / "Error".
    pub level: String,
    pub message: String,
}

type TsfnLog = ThreadsafeFunction<LogEvent, Promise<()>, LogEvent, Status, false, true, 0>;

#[napi]
pub struct JsLoggerProvider {
    log_cb: Arc<TsfnLog>,
}

#[napi]
impl JsLoggerProvider {
    #[napi(constructor)]
    pub fn new(log: Function<'_, LogEvent, Promise<()>>) -> Result<Self> {
        Ok(Self {
            log_cb: Arc::new(
                log.build_threadsafe_function()
                    .callee_handled::<false>()
                    .weak::<true>()
                    .max_queue_size::<0>()
                    .build()?,
            ),
        })
    }
}

impl JsLoggerProvider {
    pub(crate) fn as_runtime(&self) -> Arc<dyn rt::logger::LoggerProvider> {
        Arc::new(JsLoggerAdapter {
            cb: Arc::clone(&self.log_cb),
        })
    }
}

struct JsLoggerAdapter {
    cb: Arc<TsfnLog>,
}

impl std::fmt::Debug for JsLoggerAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsLoggerAdapter").finish_non_exhaustive()
    }
}

impl rt::logger::LoggerProvider for JsLoggerAdapter {
    fn log(&self, level: rt::logger::LogLevel, message: &str) {
        let payload = LogEvent {
            level: format!("{level:?}"),
            message: message.to_string(),
        };
        // Logger calls don't await — fire-and-forget.
        let _ = self.cb.call(payload, napi::threadsafe_function::ThreadsafeFunctionCallMode::Blocking);
    }
}

// ============================================================================
// _unused — silence false-positive dead-code warnings on enum variants
// the compiler doesn't see used through trait dispatch.
// ============================================================================

#[allow(dead_code)]
fn _silence_unused(_: BlockHash, _: TransactionHash, _: TxStatus, _: SegmentStatus, _: FinalizedTxData, _: RtPrivateStateId) {}
