//! Runtime callback-interface providers.
//!
//! Hosts implement these traits in their host language; the
//! contract runtime's deploy / call / submit pipelines invoke them
//! over `UniFFI`'s async-callback bridge.
//!
//! Each provider also has a paired *adapter* struct that implements
//! the runtime crate's Rust trait by delegating to the FFI callback
//! object — that's what the Rust pipeline actually holds inside
//! `Arc<dyn Trait>` once a [`ContractProviders`] bundle has been
//! built.
//!
//! Where a provider method takes/returns a midnight ledger value
//! that isn't FFI-marshalable (`ContractAddress`, `SigningKey`,
//! `ContractState<InMemoryDB>`, etc.) the wire shape is the
//! tagged-serialized bytes — the runtime crate's wallet sync layer
//! already uses this convention so the FFI side simply
//! `tagged_deserialize`s on receive and `tagged_serialize`s before
//! sending back.

use std::sync::Arc;

use async_trait::async_trait;
use moonproof_contracts::error::{ContractRuntimeError, Result as RuntimeResult};
use moonproof_contracts::providers as rt;
use moonproof_contracts::providers::{
    public_data::ZSwapAndContractState as RustZSwapAndContractState,
    ErasedProviders as RustContractProviders,
    ExportPrivateStatesOptions as RustExportPrivateStatesOptions,
    ImportConflictStrategy as RustImportConflictStrategy,
    ImportPrivateStatesOptions as RustImportPrivateStatesOptions,
    ImportPrivateStatesResult as RustImportPrivateStatesResult,
    PrivateStateExport as RustPrivateStateExport, ProveTxConfig as RustProveTxConfig,
    SigningKeyExport as RustSigningKeyExport,
};
use moonproof_contracts::types::{
    CoinPublicKey as RustCoinPublicKey, EncPublicKey as RustEncPublicKey,
};
use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::onchain_runtime::state::ContractState;
use moonproof_ledger::serialize::{tagged_deserialize, tagged_serialize};
use moonproof_ledger::signatures::SigningKey;
use moonproof_ledger::storage::db::InMemoryDB;

use crate::types::{
    CircuitId, ContractStateQueryAt, FinalizedTxData, ProverKey, TransactionId, UnshieldedBalance,
    VerifierKey, ZkConfig, Zkir,
};

// =============================================================================
// Typed transaction phase handles
//
// Opaque UniFFI Object wrappers around the runtime's typed
// `tx_phase::{UnprovenTx, ProvenTx, FinalizedTx}` newtypes. Every
// foreign provider trait method that previously rode `Vec<u8>`
// (`prove_tx`, `balance_tx`, `submit_tx`) now takes / returns these
// handles. The runtime's lazy `OnceLock<Vec<u8>>` cache means
// `to_bytes()` only serialises once per handle.
//
// Hosts that load tx bytes from disk or network use [`Self::from_bytes`];
// hosts that already hold a runtime-side typed value never see bytes at
// all on the FFI seam.
// =============================================================================

/// Pre-prove transaction phase handle. The wire form for
/// [`ProofProviderDelegate::prove_tx`]'s input.
#[derive(uniffi::Object)]
pub struct UnprovenTx {
    pub(crate) inner: moonproof_contracts::tx_phase::UnprovenTx,
}

#[uniffi::export]
impl UnprovenTx {
    /// Reconstruct from tagged-serialised bytes — the on-disk / on-wire
    /// shape compactc / proof-server already speak.
    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        bytes: Vec<u8>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let inner = moonproof_contracts::tx_phase::UnprovenTx::from_tagged_bytes(&bytes)
            .map_err(RuntimeError::from)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Tagged-serialised bytes. Lazy: the first call computes,
    /// subsequent calls return the cached buffer.
    pub fn to_bytes(&self) -> Result<Vec<u8>, RuntimeError> {
        self.inner.to_tagged_bytes().map_err(RuntimeError::from)
    }
}

impl UnprovenTx {
    pub(crate) fn from_runtime(tx: moonproof_contracts::tx_phase::UnprovenTx) -> Arc<Self> {
        Arc::new(Self { inner: tx })
    }

    pub(crate) fn into_runtime(self: Arc<Self>) -> moonproof_contracts::tx_phase::UnprovenTx {
        match Arc::try_unwrap(self) {
            Ok(h) => h.inner,
            Err(arc) => arc.inner.clone(),
        }
    }
}

/// Post-prove, pre-bind transaction phase handle. The wire form for
/// [`WalletProviderDelegate::balance_tx`]'s input and [`ProofProviderDelegate::prove_tx`]'s
/// output.
#[derive(uniffi::Object)]
pub struct ProvenTx {
    pub(crate) inner: moonproof_contracts::tx_phase::ProvenTx,
}

#[uniffi::export]
impl ProvenTx {
    /// Reconstruct from tagged-serialised bytes.
    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        bytes: Vec<u8>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let inner = moonproof_contracts::tx_phase::ProvenTx::from_tagged_bytes(&bytes)
            .map_err(RuntimeError::from)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Tagged-serialised bytes. Lazy + cached.
    pub fn to_bytes(&self) -> Result<Vec<u8>, RuntimeError> {
        self.inner.to_tagged_bytes().map_err(RuntimeError::from)
    }
}

impl ProvenTx {
    pub(crate) fn from_runtime(tx: moonproof_contracts::tx_phase::ProvenTx) -> Arc<Self> {
        Arc::new(Self { inner: tx })
    }

    pub(crate) fn into_runtime(self: Arc<Self>) -> moonproof_contracts::tx_phase::ProvenTx {
        match Arc::try_unwrap(self) {
            Ok(h) => h.inner,
            Err(arc) => arc.inner.clone(),
        }
    }
}

/// Sealed, wire-format transaction phase handle. The wire form for
/// [`MidnightProviderDelegate::submit_tx`]'s input and [`WalletProviderDelegate::balance_tx`]'s
/// output.
#[derive(uniffi::Object)]
pub struct FinalizedTx {
    pub(crate) inner: moonproof_contracts::tx_phase::FinalizedTx,
}

#[uniffi::export]
impl FinalizedTx {
    /// Reconstruct from tagged-serialised bytes.
    #[uniffi::constructor]
    pub fn from_bytes(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        bytes: Vec<u8>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let inner = moonproof_contracts::tx_phase::FinalizedTx::from_tagged_bytes(&bytes)
            .map_err(RuntimeError::from)?;
        Ok(Arc::new(Self { inner }))
    }

    /// Tagged-serialised bytes. Lazy + cached.
    pub fn to_bytes(&self) -> Result<Vec<u8>, RuntimeError> {
        self.inner.to_tagged_bytes().map_err(RuntimeError::from)
    }
}

impl FinalizedTx {
    pub(crate) fn from_runtime(tx: moonproof_contracts::tx_phase::FinalizedTx) -> Arc<Self> {
        Arc::new(Self { inner: tx })
    }

    pub(crate) fn into_runtime(self: Arc<Self>) -> moonproof_contracts::tx_phase::FinalizedTx {
        match Arc::try_unwrap(self) {
            Ok(h) => h.inner,
            Err(arc) => arc.inner.clone(),
        }
    }
}

// =============================================================================
// RuntimeError — flattened FFI error for all provider-callback paths.
// Shared with the runtime-side surface; declared in [`crate::error`].
// =============================================================================

pub use crate::error::RuntimeError;

impl From<RuntimeError> for ContractRuntimeError {
    fn from(e: RuntimeError) -> Self {
        match e {
            RuntimeError::Runtime { details } => ContractRuntimeError::Provider {
                provider: "host_callback",
                message: details,
            },
        }
    }
}

fn saturating_usize(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

fn count_to_usize(n: u64, field: &'static str) -> RuntimeResult<usize> {
    usize::try_from(n).map_err(|_| ContractRuntimeError::Provider {
        provider: "PrivateStateProviderDelegate",
        message: format!("{field}: {n} does not fit in usize"),
    })
}

fn ser<T: moonproof_ledger::serialize::Serializable + moonproof_ledger::serialize::Tagged>(
    value: &T,
    context: &'static str,
) -> RuntimeResult<Vec<u8>> {
    let mut buf = Vec::with_capacity(256);
    tagged_serialize(value, &mut buf)
        .map_err(|e| ContractRuntimeError::Serialize { context, source: e })?;
    Ok(buf)
}

fn de<T: moonproof_ledger::serialize::Deserializable + moonproof_ledger::serialize::Tagged>(
    bytes: &[u8],
    context: &'static str,
) -> RuntimeResult<T> {
    tagged_deserialize::<T>(&mut std::io::Cursor::new(bytes))
        .map_err(|e| ContractRuntimeError::Deserialize { context, source: e })
}

fn into_runtime<T>(r: Result<T, RuntimeError>) -> RuntimeResult<T> {
    r.map_err(ContractRuntimeError::from)
}

// =============================================================================
// Newtype Records that match the runtime's primitive provider types.
// =============================================================================

/// Caller's Zswap coin public key. 32 bytes.
#[derive(Clone, uniffi::Record)]
pub struct CoinPublicKey {
    pub bytes: Vec<u8>,
}

impl From<RustCoinPublicKey> for CoinPublicKey {
    fn from(v: RustCoinPublicKey) -> Self {
        Self {
            bytes: v.0.to_vec(),
        }
    }
}

impl TryFrom<CoinPublicKey> for RustCoinPublicKey {
    type Error = RuntimeError;
    fn try_from(v: CoinPublicKey) -> Result<Self, Self::Error> {
        let arr = <[u8; 32]>::try_from(v.bytes.as_slice()).map_err(|_| RuntimeError::Runtime {
            details: format!("CoinPublicKey: expected 32 bytes, got {}", v.bytes.len()),
        })?;
        Ok(RustCoinPublicKey(arr))
    }
}

/// Caller's Zswap encryption public key. 32 bytes.
#[derive(Clone, uniffi::Record)]
pub struct EncPublicKey {
    pub bytes: Vec<u8>,
}

impl From<RustEncPublicKey> for EncPublicKey {
    fn from(v: RustEncPublicKey) -> Self {
        Self {
            bytes: v.0.to_vec(),
        }
    }
}

impl TryFrom<EncPublicKey> for RustEncPublicKey {
    type Error = RuntimeError;
    fn try_from(v: EncPublicKey) -> Result<Self, Self::Error> {
        let arr = <[u8; 32]>::try_from(v.bytes.as_slice()).map_err(|_| RuntimeError::Runtime {
            details: format!("EncPublicKey: expected 32 bytes, got {}", v.bytes.len()),
        })?;
        Ok(RustEncPublicKey(arr))
    }
}

/// Tagged-serialized contract address (32 bytes). Hosts that already
/// hold a Bech32m-encoded address parse via
/// [`crate::wallet::address`] then call [`Self::bytes`] for the wire
/// shape the runtime providers expect.
#[derive(Clone, uniffi::Record)]
pub struct ContractAddressBytes {
    pub bytes: Vec<u8>,
}

impl ContractAddressBytes {
    #[allow(clippy::wrong_self_convention)] // FFI converter named by convention
    pub(crate) fn into_rust(&self) -> RuntimeResult<ContractAddress> {
        de(&self.bytes, "ContractAddress")
    }

    pub(crate) fn from_rust(addr: &ContractAddress) -> RuntimeResult<Self> {
        Ok(Self {
            bytes: ser(addr, "ContractAddress")?,
        })
    }
}

/// Tagged-serialized signing key. Treat the bytes as secret material.
#[derive(Clone, uniffi::Record)]
pub struct SigningKeyBytes {
    pub bytes: Vec<u8>,
}

impl SigningKeyBytes {
    #[allow(clippy::wrong_self_convention)] // FFI converter named by convention
    pub(crate) fn into_rust(&self) -> RuntimeResult<SigningKey> {
        de(&self.bytes, "SigningKey")
    }

    pub(crate) fn from_rust(key: &SigningKey) -> RuntimeResult<Self> {
        Ok(Self {
            bytes: ser(key, "SigningKey")?,
        })
    }
}

/// Per-call configuration for a [`ProofProviderDelegate::prove_tx`]
/// invocation.
#[derive(Clone, uniffi::Record, Default)]
pub struct ProveTxConfig {
    pub timeout_ms: Option<u64>,
}

impl From<ProveTxConfig> for RustProveTxConfig {
    fn from(v: ProveTxConfig) -> Self {
        Self {
            timeout_ms: v.timeout_ms,
        }
    }
}

impl From<&RustProveTxConfig> for ProveTxConfig {
    fn from(v: &RustProveTxConfig) -> Self {
        Self {
            timeout_ms: v.timeout_ms,
        }
    }
}

// =============================================================================
// PrivateStateProviderDelegate DTOs.
// =============================================================================

#[derive(Clone, Copy, uniffi::Enum)]
pub enum ImportConflictStrategy {
    Skip,
    Overwrite,
    Error,
}

impl From<ImportConflictStrategy> for RustImportConflictStrategy {
    fn from(v: ImportConflictStrategy) -> Self {
        match v {
            ImportConflictStrategy::Skip => Self::Skip,
            ImportConflictStrategy::Overwrite => Self::Overwrite,
            ImportConflictStrategy::Error => Self::Error,
        }
    }
}

impl From<RustImportConflictStrategy> for ImportConflictStrategy {
    fn from(v: RustImportConflictStrategy) -> Self {
        match v {
            RustImportConflictStrategy::Skip => Self::Skip,
            RustImportConflictStrategy::Overwrite => Self::Overwrite,
            RustImportConflictStrategy::Error => Self::Error,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct PrivateStateExport {
    pub format: String,
    pub encrypted_payload: String,
    pub salt: String,
}

impl From<RustPrivateStateExport> for PrivateStateExport {
    fn from(v: RustPrivateStateExport) -> Self {
        Self {
            format: v.format,
            encrypted_payload: v.encrypted_payload,
            salt: v.salt,
        }
    }
}

impl From<PrivateStateExport> for RustPrivateStateExport {
    fn from(v: PrivateStateExport) -> Self {
        Self {
            format: v.format,
            encrypted_payload: v.encrypted_payload,
            salt: v.salt,
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct SigningKeyExport {
    pub format: String,
    pub encrypted_payload: String,
    pub salt: String,
}

impl From<RustSigningKeyExport> for SigningKeyExport {
    fn from(v: RustSigningKeyExport) -> Self {
        Self {
            format: v.format,
            encrypted_payload: v.encrypted_payload,
            salt: v.salt,
        }
    }
}

impl From<SigningKeyExport> for RustSigningKeyExport {
    fn from(v: SigningKeyExport) -> Self {
        Self {
            format: v.format,
            encrypted_payload: v.encrypted_payload,
            salt: v.salt,
        }
    }
}

#[derive(Clone, uniffi::Record, Default)]
pub struct ExportPrivateStatesOptions {
    pub password: Option<String>,
    pub max_states: Option<u64>,
}

impl From<ExportPrivateStatesOptions> for RustExportPrivateStatesOptions {
    fn from(v: ExportPrivateStatesOptions) -> Self {
        Self {
            password: v.password,
            max_states: v.max_states.map(saturating_usize),
        }
    }
}

#[derive(Clone, uniffi::Record, Default)]
pub struct ImportPrivateStatesOptions {
    pub password: Option<String>,
    pub conflict_strategy: Option<ImportConflictStrategy>,
    pub max_states: Option<u64>,
}

impl From<ImportPrivateStatesOptions> for RustImportPrivateStatesOptions {
    fn from(v: ImportPrivateStatesOptions) -> Self {
        Self {
            password: v.password,
            conflict_strategy: v
                .conflict_strategy
                .map_or_else(Default::default, Into::into),
            max_states: v.max_states.map(saturating_usize),
        }
    }
}

#[derive(Clone, uniffi::Record, Default)]
pub struct ImportPrivateStatesResult {
    pub imported: u64,
    pub skipped: u64,
    pub overwritten: u64,
}

impl From<RustImportPrivateStatesResult> for ImportPrivateStatesResult {
    fn from(v: RustImportPrivateStatesResult) -> Self {
        Self {
            imported: v.imported as u64,
            skipped: v.skipped as u64,
            overwritten: v.overwritten as u64,
        }
    }
}

// =============================================================================
// Tagged-bytes wrappers for ContractState / UnshieldedBalances /
// ZSwapAndContractState.
// =============================================================================

/// Tagged-serialized [`ContractState`] (`ContractState<InMemoryDB>`)
/// — the wire shape used at FFI for any provider method that
/// produces a deployed-contract state snapshot.
#[derive(Clone, uniffi::Record)]
pub struct ContractStateBytes {
    pub bytes: Vec<u8>,
}

impl ContractStateBytes {
    #[allow(clippy::wrong_self_convention)] // FFI converter named by convention
    pub(crate) fn into_rust(&self) -> RuntimeResult<ContractState<InMemoryDB>> {
        de(&self.bytes, "ContractState")
    }

    pub(crate) fn from_rust(state: &ContractState<InMemoryDB>) -> RuntimeResult<Self> {
        Ok(Self {
            bytes: ser(state, "ContractState")?,
        })
    }
}

/// Wire-shape triple returned by
/// [`PublicDataProviderDelegate::query_zswap_and_contract_state`]. The
/// midnight types ride as tagged-serialized bytes per the runtime
/// crate's own `ZSwapAndContractState` definition.
#[derive(Clone, uniffi::Record)]
pub struct ZSwapAndContractState {
    pub zswap_chain_state_bytes: Vec<u8>,
    pub contract_state: ContractStateBytes,
    pub ledger_parameters_bytes: Vec<u8>,
}

// =============================================================================
// Provider callback interfaces.
// =============================================================================

/// Retrieves the ZK artifacts (`zkir`, prover key, verifier key) for
/// a given circuit id. Hosts implement against any storage they
/// like (filesystem, embedded resources, HTTP, etc.).
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait ZkConfigProviderDelegate: Send + Sync {
    async fn get_zkir(&self, circuit_id: CircuitId) -> Result<Zkir, RuntimeError>;
    async fn get_prover_key(&self, circuit_id: CircuitId) -> Result<ProverKey, RuntimeError>;
    async fn get_verifier_key(&self, circuit_id: CircuitId) -> Result<VerifierKey, RuntimeError>;
    async fn get(&self, circuit_id: CircuitId) -> Result<ZkConfig, RuntimeError>;
}

pub(crate) struct ZkConfigProviderAdapter {
    inner: std::sync::Arc<dyn ZkConfigProviderDelegate>,
}

impl ZkConfigProviderAdapter {
    pub(crate) fn new(inner: std::sync::Arc<dyn ZkConfigProviderDelegate>) -> Self {
        Self { inner }
    }
}

impl std::fmt::Debug for ZkConfigProviderAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZkConfigProviderAdapter")
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl moonproof_contracts::providers::ZkConfigProvider for ZkConfigProviderAdapter {
    async fn get_zkir(
        &self,
        circuit_id: &moonproof_runtime::CircuitId,
    ) -> RuntimeResult<moonproof_runtime::Zkir> {
        let z = into_runtime(self.inner.get_zkir(circuit_id.clone().into()).await)?;
        Ok(z.into())
    }

    async fn get_prover_key(
        &self,
        circuit_id: &moonproof_runtime::CircuitId,
    ) -> RuntimeResult<moonproof_runtime::ProverKey> {
        let z = into_runtime(self.inner.get_prover_key(circuit_id.clone().into()).await)?;
        Ok(z.into())
    }

    async fn get_verifier_key(
        &self,
        circuit_id: &moonproof_runtime::CircuitId,
    ) -> RuntimeResult<moonproof_runtime::VerifierKey> {
        let z = into_runtime(self.inner.get_verifier_key(circuit_id.clone().into()).await)?;
        Ok(z.into())
    }

    async fn get(
        &self,
        circuit_id: &moonproof_runtime::CircuitId,
    ) -> RuntimeResult<moonproof_runtime::ZkConfig> {
        let z = into_runtime(self.inner.get(circuit_id.clone().into()).await)?;
        Ok(z.into())
    }
}

/// Computes ZK proofs for an unproven transaction. The host receives an
/// opaque [`UnprovenTx`] handle (call `to_bytes()` to inspect the wire
/// form) and returns an opaque [`ProvenTx`] handle.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait ProofProviderDelegate: Send + Sync {
    async fn prove_tx(
        &self,
        unproven: Arc<UnprovenTx>,
        config: ProveTxConfig,
    ) -> Result<Arc<ProvenTx>, RuntimeError>;
}

pub(crate) struct ProofProviderAdapter {
    inner: std::sync::Arc<dyn ProofProviderDelegate>,
}

impl ProofProviderAdapter {
    pub(crate) fn new(inner: std::sync::Arc<dyn ProofProviderDelegate>) -> Self {
        Self { inner }
    }
}

impl std::fmt::Debug for ProofProviderAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProofProviderAdapter")
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl moonproof_contracts::providers::ProofProvider for ProofProviderAdapter {
    async fn prove_tx(
        &self,
        tx: moonproof_contracts::tx_phase::UnprovenTx,
        config: &RustProveTxConfig,
    ) -> RuntimeResult<moonproof_contracts::tx_phase::ProvenTx> {
        let cfg = ProveTxConfig::from(config);
        let handle = UnprovenTx::from_runtime(tx);
        let proven = into_runtime(self.inner.prove_tx(handle, cfg).await)?;
        Ok(proven.into_runtime())
    }
}

/// Submits a finalized transaction to a Midnight node. The host
/// receives an opaque [`FinalizedTx`] handle (call `to_bytes()` to
/// inspect the wire form) and returns the chain-assigned
/// [`TransactionId`].
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait MidnightProviderDelegate: Send + Sync {
    async fn submit_tx(&self, finalized: Arc<FinalizedTx>) -> Result<TransactionId, RuntimeError>;
}

pub(crate) struct MidnightProviderAdapter {
    inner: std::sync::Arc<dyn MidnightProviderDelegate>,
}

impl MidnightProviderAdapter {
    pub(crate) fn new(inner: std::sync::Arc<dyn MidnightProviderDelegate>) -> Self {
        Self { inner }
    }
}

impl std::fmt::Debug for MidnightProviderAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MidnightProviderAdapter")
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl moonproof_contracts::providers::MidnightProvider for MidnightProviderAdapter {
    async fn submit_tx(
        &self,
        tx: moonproof_contracts::tx_phase::FinalizedTx,
    ) -> RuntimeResult<moonproof_runtime::TransactionId> {
        let handle = FinalizedTx::from_runtime(tx);
        let id = into_runtime(self.inner.submit_tx(handle).await)?;
        Ok(id.into())
    }
}

/// Balances a proven, not-yet-sealed transaction (attaches dust /
/// zswap fee coins) and exposes the caller's Zswap public keys. The
/// host receives an opaque [`ProvenTx`] handle and returns an opaque
/// [`FinalizedTx`] handle.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait WalletProviderDelegate: Send + Sync {
    async fn balance_tx(
        &self,
        proven: Arc<ProvenTx>,
        ttl_ms: Option<i64>,
    ) -> Result<Arc<FinalizedTx>, RuntimeError>;

    async fn coin_public_key(&self) -> Result<CoinPublicKey, RuntimeError>;
    async fn encryption_public_key(&self) -> Result<EncPublicKey, RuntimeError>;
}

pub(crate) struct WalletProviderAdapter {
    inner: std::sync::Arc<dyn WalletProviderDelegate>,
    /// Cached coin / encryption keys — the runtime interface exposes them
    /// as synchronous getters but `UniFFI` callback interfaces only
    /// permit `async fn`. The bundle constructor primes the cache once
    /// during construction; the synchronous getters return the cached
    /// value.
    coin_pk: RustCoinPublicKey,
    enc_pk: RustEncPublicKey,
}

impl WalletProviderAdapter {
    pub(crate) fn new(
        inner: std::sync::Arc<dyn WalletProviderDelegate>,
        coin_pk: RustCoinPublicKey,
        enc_pk: RustEncPublicKey,
    ) -> Self {
        Self {
            inner,
            coin_pk,
            enc_pk,
        }
    }
}

impl std::fmt::Debug for WalletProviderAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WalletProviderAdapter")
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl moonproof_contracts::providers::WalletProvider for WalletProviderAdapter {
    async fn balance_tx(
        &self,
        tx: moonproof_contracts::tx_phase::ProvenTx,
        ttl_ms: Option<i64>,
    ) -> RuntimeResult<moonproof_contracts::tx_phase::FinalizedTx> {
        let handle = ProvenTx::from_runtime(tx);
        let finalized = into_runtime(self.inner.balance_tx(handle, ttl_ms).await)?;
        Ok(finalized.into_runtime())
    }

    fn coin_public_key(&self) -> RustCoinPublicKey {
        self.coin_pk
    }

    fn encryption_public_key(&self) -> RustEncPublicKey {
        self.enc_pk
    }
}

/// Manages per-`PrivateStateId` state blobs and per-contract-address
/// signing keys. Mirrors TS `PrivateStateProviderDelegate`.
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait PrivateStateProviderDelegate: Send + Sync {
    async fn set_contract_address(&self, address: ContractAddressBytes)
        -> Result<(), RuntimeError>;

    async fn set(&self, private_state_id: String, state: Vec<u8>) -> Result<(), RuntimeError>;
    async fn get(&self, private_state_id: String) -> Result<Option<Vec<u8>>, RuntimeError>;
    async fn remove(&self, private_state_id: String) -> Result<(), RuntimeError>;
    async fn clear(&self) -> Result<(), RuntimeError>;

    async fn set_signing_key(
        &self,
        address: ContractAddressBytes,
        signing_key: SigningKeyBytes,
    ) -> Result<(), RuntimeError>;
    async fn get_signing_key(
        &self,
        address: ContractAddressBytes,
    ) -> Result<Option<SigningKeyBytes>, RuntimeError>;
    async fn remove_signing_key(&self, address: ContractAddressBytes) -> Result<(), RuntimeError>;
    async fn clear_signing_keys(&self) -> Result<(), RuntimeError>;

    async fn export_private_states(
        &self,
        options: ExportPrivateStatesOptions,
    ) -> Result<PrivateStateExport, RuntimeError>;
    async fn import_private_states(
        &self,
        export: PrivateStateExport,
        options: ImportPrivateStatesOptions,
    ) -> Result<ImportPrivateStatesResult, RuntimeError>;
    async fn export_signing_keys(
        &self,
        options: ExportPrivateStatesOptions,
    ) -> Result<SigningKeyExport, RuntimeError>;
    async fn import_signing_keys(
        &self,
        export: SigningKeyExport,
        options: ImportPrivateStatesOptions,
    ) -> Result<ImportPrivateStatesResult, RuntimeError>;
}

pub(crate) struct PrivateStateProviderAdapter {
    inner: std::sync::Arc<dyn PrivateStateProviderDelegate>,
}

impl PrivateStateProviderAdapter {
    pub(crate) fn new(inner: std::sync::Arc<dyn PrivateStateProviderDelegate>) -> Self {
        Self { inner }
    }
}

impl std::fmt::Debug for PrivateStateProviderAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrivateStateProviderAdapter")
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl moonproof_contracts::providers::PrivateStateProvider for PrivateStateProviderAdapter {
    async fn set_contract_address(&self, address: &ContractAddress) -> RuntimeResult<()> {
        let bytes = ContractAddressBytes::from_rust(address)?;
        into_runtime(self.inner.set_contract_address(bytes).await)
    }

    async fn set(
        &self,
        private_state_id: &moonproof_runtime::PrivateStateId,
        state: Vec<u8>,
    ) -> RuntimeResult<()> {
        into_runtime(self.inner.set(private_state_id.0.clone(), state).await)
    }

    async fn get(
        &self,
        private_state_id: &moonproof_runtime::PrivateStateId,
    ) -> RuntimeResult<Option<Vec<u8>>> {
        into_runtime(self.inner.get(private_state_id.0.clone()).await)
    }

    async fn remove(
        &self,
        private_state_id: &moonproof_runtime::PrivateStateId,
    ) -> RuntimeResult<()> {
        into_runtime(self.inner.remove(private_state_id.0.clone()).await)
    }

    async fn clear(&self) -> RuntimeResult<()> {
        into_runtime(self.inner.clear().await)
    }

    async fn set_signing_key(
        &self,
        address: &ContractAddress,
        signing_key: SigningKey,
    ) -> RuntimeResult<()> {
        let addr_bytes = ContractAddressBytes::from_rust(address)?;
        let key_bytes = SigningKeyBytes::from_rust(&signing_key)?;
        into_runtime(self.inner.set_signing_key(addr_bytes, key_bytes).await)
    }

    async fn get_signing_key(
        &self,
        address: &ContractAddress,
    ) -> RuntimeResult<Option<SigningKey>> {
        let addr_bytes = ContractAddressBytes::from_rust(address)?;
        let res = into_runtime(self.inner.get_signing_key(addr_bytes).await)?;
        match res {
            None => Ok(None),
            Some(b) => Ok(Some(b.into_rust()?)),
        }
    }

    async fn remove_signing_key(&self, address: &ContractAddress) -> RuntimeResult<()> {
        let addr_bytes = ContractAddressBytes::from_rust(address)?;
        into_runtime(self.inner.remove_signing_key(addr_bytes).await)
    }

    async fn clear_signing_keys(&self) -> RuntimeResult<()> {
        into_runtime(self.inner.clear_signing_keys().await)
    }

    async fn export_private_states(
        &self,
        options: &RustExportPrivateStatesOptions,
    ) -> RuntimeResult<RustPrivateStateExport> {
        let opts = ExportPrivateStatesOptions {
            password: options.password.clone(),
            max_states: options.max_states.map(|n| n as u64),
        };
        let res = into_runtime(self.inner.export_private_states(opts).await)?;
        Ok(res.into())
    }

    async fn import_private_states(
        &self,
        export: &RustPrivateStateExport,
        options: &RustImportPrivateStatesOptions,
    ) -> RuntimeResult<RustImportPrivateStatesResult> {
        let exp = PrivateStateExport::from(export.clone());
        let opts = ImportPrivateStatesOptions {
            password: options.password.clone(),
            conflict_strategy: Some(options.conflict_strategy.into()),
            max_states: options.max_states.map(|n| n as u64),
        };
        let res = into_runtime(self.inner.import_private_states(exp, opts).await)?;
        Ok(RustImportPrivateStatesResult {
            imported: count_to_usize(res.imported, "ImportPrivateStatesResult.imported")?,
            skipped: count_to_usize(res.skipped, "ImportPrivateStatesResult.skipped")?,
            overwritten: count_to_usize(res.overwritten, "ImportPrivateStatesResult.overwritten")?,
        })
    }

    async fn export_signing_keys(
        &self,
        options: &moonproof_contracts::providers::private_state::ExportSigningKeysOptions,
    ) -> RuntimeResult<RustSigningKeyExport> {
        let opts = ExportPrivateStatesOptions {
            password: options.password.clone(),
            max_states: options.max_keys.map(|n| n as u64),
        };
        let res = into_runtime(self.inner.export_signing_keys(opts).await)?;
        Ok(res.into())
    }

    async fn import_signing_keys(
        &self,
        export: &RustSigningKeyExport,
        options: &moonproof_contracts::providers::private_state::ImportSigningKeysOptions,
    ) -> RuntimeResult<moonproof_contracts::providers::private_state::ImportSigningKeysResult> {
        let exp = SigningKeyExport::from(export.clone());
        let opts = ImportPrivateStatesOptions {
            password: options.password.clone(),
            conflict_strategy: Some(options.conflict_strategy.into()),
            max_states: options.max_keys.map(|n| n as u64),
        };
        let res = into_runtime(self.inner.import_signing_keys(exp, opts).await)?;
        Ok(
            moonproof_contracts::providers::private_state::ImportSigningKeysResult {
                imported: count_to_usize(res.imported, "ImportPrivateStatesResult.imported")?,
                skipped: count_to_usize(res.skipped, "ImportPrivateStatesResult.skipped")?,
                overwritten: count_to_usize(
                    res.overwritten,
                    "ImportPrivateStatesResult.overwritten",
                )?,
            },
        )
    }
}

/// Read-only chain queries + contract-event watch helpers. Hosts that
/// don't need a custom impl can use the built-in
/// [`crate::indexer::IndexerClient`] wrapped via
/// [`indexer_public_data_provider`].
#[uniffi::export(with_foreign)]
#[async_trait]
pub trait PublicDataProviderDelegate: Send + Sync {
    async fn query_contract_state(
        &self,
        address: ContractAddressBytes,
        at: Option<ContractStateQueryAt>,
    ) -> Result<Option<ContractStateBytes>, RuntimeError>;

    async fn query_zswap_and_contract_state(
        &self,
        address: ContractAddressBytes,
        at: Option<ContractStateQueryAt>,
    ) -> Result<Option<ZSwapAndContractState>, RuntimeError>;

    async fn query_deploy_contract_state(
        &self,
        address: ContractAddressBytes,
    ) -> Result<Option<ContractStateBytes>, RuntimeError>;

    async fn query_unshielded_balances(
        &self,
        address: ContractAddressBytes,
        at: Option<ContractStateQueryAt>,
    ) -> Result<Option<Vec<UnshieldedBalance>>, RuntimeError>;

    async fn watch_for_deploy_tx_data(
        &self,
        address: ContractAddressBytes,
    ) -> Result<FinalizedTxData, RuntimeError>;

    async fn watch_for_tx_data(
        &self,
        tx_id: TransactionId,
    ) -> Result<FinalizedTxData, RuntimeError>;

    async fn watch_for_contract_state(
        &self,
        address: ContractAddressBytes,
    ) -> Result<ContractStateBytes, RuntimeError>;

    async fn watch_for_unshielded_balances(
        &self,
        address: ContractAddressBytes,
    ) -> Result<Vec<UnshieldedBalance>, RuntimeError>;
}

pub(crate) struct PublicDataProviderAdapter {
    inner: std::sync::Arc<dyn PublicDataProviderDelegate>,
}

impl PublicDataProviderAdapter {
    pub(crate) fn new(inner: std::sync::Arc<dyn PublicDataProviderDelegate>) -> Self {
        Self { inner }
    }
}

impl std::fmt::Debug for PublicDataProviderAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PublicDataProviderAdapter")
            .finish_non_exhaustive()
    }
}

fn map_query_at(
    at: Option<&moonproof_contracts::ContractStateQueryAt>,
) -> Option<ContractStateQueryAt> {
    at.cloned().map(|v| match v {
        moonproof_contracts::ContractStateQueryAt::BlockHeight(h) => {
            ContractStateQueryAt::BlockHeight { height: h }
        }
        moonproof_contracts::ContractStateQueryAt::BlockHash(h) => {
            ContractStateQueryAt::BlockHashAt { hash: h.into() }
        }
    })
}

fn unshielded_balances_from_ffi(
    v: Vec<UnshieldedBalance>,
) -> RuntimeResult<moonproof_contracts::UnshieldedBalances> {
    v.into_iter()
        .map(|b| {
            let bal = b
                .balance
                .parse::<u128>()
                .map_err(|e| ContractRuntimeError::Provider {
                    provider: "PublicDataProviderDelegate",
                    message: format!("UnshieldedBalance.balance: {e}"),
                })?;
            let token =
                hex::decode(&b.token_type_hex).map_err(|e| ContractRuntimeError::Provider {
                    provider: "PublicDataProviderDelegate",
                    message: format!("UnshieldedBalance.token_type_hex: {e}"),
                })?;
            let token_arr = <[u8; 32]>::try_from(token.as_slice()).map_err(|_| {
                ContractRuntimeError::Provider {
                    provider: "PublicDataProviderDelegate",
                    message: format!(
                        "UnshieldedBalance.token_type_hex: expected 32 bytes, got {}",
                        token.len()
                    ),
                }
            })?;
            Ok(moonproof_contracts::UnshieldedBalance {
                balance: bal,
                token_type: token_arr,
            })
        })
        .collect()
}

fn finalized_to_rust(v: FinalizedTxData) -> RuntimeResult<moonproof_contracts::FinalizedTxData> {
    use std::collections::BTreeMap;
    let segment_status_map = match v.segment_status_map {
        None => None,
        Some(m) => {
            let mut out = BTreeMap::new();
            for (k, v) in m {
                let id = k
                    .parse::<u16>()
                    .map_err(|e| ContractRuntimeError::Provider {
                        provider: "PublicDataProviderDelegate",
                        message: format!(
                            "FinalizedTxData.segment_status_map: bad u16 segment id `{k}`: {e}"
                        ),
                    })?;
                let status = match v {
                    crate::types::SegmentStatus::Success => {
                        moonproof_contracts::SegmentStatus::Success
                    }
                    crate::types::SegmentStatus::Fail => moonproof_contracts::SegmentStatus::Fail,
                };
                out.insert(id, status);
            }
            Some(out)
        }
    };
    let status = match v.status {
        crate::types::TxStatus::FailEntirely => moonproof_contracts::TxStatus::FailEntirely,
        crate::types::TxStatus::FailFallible => moonproof_contracts::TxStatus::FailFallible,
        crate::types::TxStatus::SucceedEntirely => moonproof_contracts::TxStatus::SucceedEntirely,
    };
    Ok(moonproof_contracts::FinalizedTxData {
        tx_id: v.tx_id.into(),
        identifiers: v.identifiers.into_iter().map(Into::into).collect(),
        tx_hash: v.tx_hash.into(),
        block_hash: v.block_hash.into(),
        block_height: v.block_height,
        block_timestamp_ms: v.block_timestamp_ms,
        block_author: v.block_author,
        indexer_id: v.indexer_id,
        protocol_version: moonproof_wallet::ProtocolVersion(v.protocol_version),
        status,
        segment_status_map,
        fees: moonproof_contracts::Fees {
            paid_fees: v.fees.paid_fees,
            estimated_fees: v.fees.estimated_fees,
        },
        unshielded: moonproof_contracts::UnshieldedUtxos::default(),
        tx_bytes: v.tx_bytes,
    })
}

#[async_trait]
impl moonproof_contracts::providers::PublicDataProvider for PublicDataProviderAdapter {
    async fn query_contract_state(
        &self,
        address: &ContractAddress,
        at: Option<moonproof_contracts::ContractStateQueryAt>,
    ) -> RuntimeResult<Option<ContractState<InMemoryDB>>> {
        let addr = ContractAddressBytes::from_rust(address)?;
        let res = into_runtime(
            self.inner
                .query_contract_state(addr, map_query_at(at.as_ref()))
                .await,
        )?;
        match res {
            None => Ok(None),
            Some(b) => Ok(Some(b.into_rust()?)),
        }
    }

    async fn query_zswap_and_contract_state(
        &self,
        address: &ContractAddress,
        at: Option<moonproof_contracts::ContractStateQueryAt>,
    ) -> RuntimeResult<Option<RustZSwapAndContractState>> {
        let addr = ContractAddressBytes::from_rust(address)?;
        let res = into_runtime(
            self.inner
                .query_zswap_and_contract_state(addr, map_query_at(at.as_ref()))
                .await,
        )?;
        match res {
            None => Ok(None),
            Some(s) => Ok(Some(RustZSwapAndContractState {
                zswap_chain_state_bytes: s.zswap_chain_state_bytes,
                contract_state: s.contract_state.into_rust()?,
                ledger_parameters_bytes: s.ledger_parameters_bytes,
            })),
        }
    }

    async fn query_deploy_contract_state(
        &self,
        address: &ContractAddress,
    ) -> RuntimeResult<Option<ContractState<InMemoryDB>>> {
        let addr = ContractAddressBytes::from_rust(address)?;
        let res = into_runtime(self.inner.query_deploy_contract_state(addr).await)?;
        match res {
            None => Ok(None),
            Some(b) => Ok(Some(b.into_rust()?)),
        }
    }

    async fn query_unshielded_balances(
        &self,
        address: &ContractAddress,
        at: Option<moonproof_contracts::ContractStateQueryAt>,
    ) -> RuntimeResult<Option<moonproof_contracts::UnshieldedBalances>> {
        let addr = ContractAddressBytes::from_rust(address)?;
        let res = into_runtime(
            self.inner
                .query_unshielded_balances(addr, map_query_at(at.as_ref()))
                .await,
        )?;
        match res {
            None => Ok(None),
            Some(v) => Ok(Some(unshielded_balances_from_ffi(v)?)),
        }
    }

    async fn watch_for_deploy_tx_data(
        &self,
        address: &ContractAddress,
    ) -> RuntimeResult<moonproof_contracts::FinalizedTxData> {
        let addr = ContractAddressBytes::from_rust(address)?;
        let res = into_runtime(self.inner.watch_for_deploy_tx_data(addr).await)?;
        finalized_to_rust(res)
    }

    async fn watch_for_tx_data(
        &self,
        tx_id: &moonproof_runtime::TransactionId,
    ) -> RuntimeResult<moonproof_contracts::FinalizedTxData> {
        let res = into_runtime(self.inner.watch_for_tx_data(tx_id.clone().into()).await)?;
        finalized_to_rust(res)
    }

    async fn watch_for_contract_state(
        &self,
        address: &ContractAddress,
    ) -> RuntimeResult<ContractState<InMemoryDB>> {
        let addr = ContractAddressBytes::from_rust(address)?;
        let res = into_runtime(self.inner.watch_for_contract_state(addr).await)?;
        res.into_rust()
    }

    async fn watch_for_unshielded_balances(
        &self,
        address: &ContractAddress,
    ) -> RuntimeResult<moonproof_contracts::UnshieldedBalances> {
        let addr = ContractAddressBytes::from_rust(address)?;
        let res = into_runtime(self.inner.watch_for_unshielded_balances(addr).await)?;
        unshielded_balances_from_ffi(res)
    }

    async fn contract_state_stream(
        &self,
        _address: &ContractAddress,
        _start: moonproof_contracts::ContractStateStreamStart,
    ) -> RuntimeResult<
        moonproof_contracts::providers::public_data::PublicDataStream<ContractState<InMemoryDB>>,
    > {
        Err(ContractRuntimeError::Provider {
            provider: "PublicDataProviderDelegate",
            message: "contract_state_stream is not exposed via FFI; use \
                      open_contract_action_subscription instead and apply state \
                      transitions client-side"
                .to_owned(),
        })
    }

    async fn unshielded_balances_stream(
        &self,
        _address: &ContractAddress,
        _start: moonproof_contracts::ContractStateStreamStart,
    ) -> RuntimeResult<
        moonproof_contracts::providers::public_data::PublicDataStream<
            moonproof_contracts::UnshieldedBalances,
        >,
    > {
        Err(ContractRuntimeError::Provider {
            provider: "PublicDataProviderDelegate",
            message: "unshielded_balances_stream is not exposed via FFI; poll \
                      query_unshielded_balances on a host-controlled timer"
                .to_owned(),
        })
    }
}

// =============================================================================
// Unified provider classes
//
// One public Object per provider slot. Built-ins and host callbacks
// both produce instances of the same class via static factory methods
// (`in_process`, `stateless`, `indexer`, `from`, ...). Adding
// a new built-in impl is just adding another factory method — no new
// public type to learn.
//
// The builder's `with_*(provider)` methods take exactly these classes;
// `ContractProviders.proof() / .wallet() / ...` accessors return them.
// =============================================================================

use crate::error::IndexerError;
use crate::node::{NodeClient, SubmissionStage};
use crate::prover::Prover;

/// ZK-proof provider. Construct via a static factory:
/// [`Self::in_process`] for in-process proving via a [`Prover`] engine,
/// [`Self::from`] to plug a host-implemented
/// [`ProofProviderDelegate`] (e.g. remote HTTP proof server, dApp
/// connector).
#[derive(uniffi::Object)]
pub struct ProofProvider {
    pub(crate) inner: Arc<dyn moonproof_contracts::providers::ProofProvider>,
}

#[uniffi::export]
impl ProofProvider {
    /// Wrap a host-implemented [`ProofProviderDelegate`] (remote proof
    /// server, dApp connector, custom). Builder accepts the result via
    /// [`crate::builtin_providers::ContractProvidersBuilder::with_proof`].
    #[uniffi::constructor]
    pub fn from_delegate(delegate: std::sync::Arc<dyn ProofProviderDelegate>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(ProofProviderAdapter::new(delegate)),
        })
    }

    /// In-process ZK proving via the given [`Prover`] engine.
    /// Suitable for deploys + maintenance txs (no contract-circuit key
    /// resolution needed). For call-tx flows attach a
    /// [`ZkConfigProvider`] via [`Self::in_process_with_zk_config`].
    #[uniffi::constructor]
    pub fn in_process(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        prover: Arc<Prover>,
    ) -> Arc<Self> {
        let engine = moonproof_prover::EngineProvingProvider::new(prover.engine());
        Arc::new(Self {
            inner: Arc::new(rt::in_process_proof::InProcessProofProvider::new(engine)),
        })
    }

    /// In-process ZK proving with attached [`ZkConfigProvider`] for
    /// contract-circuit key resolution. Required for call-tx proving.
    #[uniffi::constructor]
    pub fn in_process_with_zk_config(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        prover: Arc<Prover>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        zk_config: Arc<ZkConfigProvider>,
    ) -> Arc<Self> {
        let engine = moonproof_prover::EngineProvingProvider::new(prover.engine());
        let inner = rt::in_process_proof::InProcessProofProvider::new(engine)
            .with_zk_config(zk_config.inner.clone());
        Arc::new(Self {
            inner: Arc::new(inner),
        })
    }
}

/// Wallet provider — balances proven txs + exposes Zswap public keys.
#[derive(uniffi::Object)]
pub struct WalletProvider {
    pub(crate) inner: Arc<dyn moonproof_contracts::providers::WalletProvider>,
}

#[uniffi::export]
impl WalletProvider {
    /// Wrap a host-implemented [`WalletProviderDelegate`]. The host's
    /// async key getters are queried once during construction and the
    /// values cached.
    #[uniffi::constructor]
    pub async fn from_delegate(
        delegate: std::sync::Arc<dyn WalletProviderDelegate>,
    ) -> Result<Arc<Self>, RuntimeError> {
        let coin_pk_ffi = delegate.coin_public_key().await?;
        let enc_pk_ffi = delegate.encryption_public_key().await?;
        let coin_pk = RustCoinPublicKey::try_from(coin_pk_ffi)?;
        let enc_pk = RustEncPublicKey::try_from(enc_pk_ffi)?;
        Ok(Arc::new(Self {
            inner: Arc::new(WalletProviderAdapter::new(delegate, coin_pk, enc_pk)),
        }))
    }

    /// Stateless wallet — seals a proven contract tx and exposes the
    /// caller's Zswap coin / encryption public keys. Suitable for
    /// tests + flows that drive contracts without dust-fee balancing.
    #[uniffi::constructor]
    pub fn stateless(
        coin_public_key: CoinPublicKey,
        encryption_public_key: EncPublicKey,
    ) -> Result<Arc<Self>, RuntimeError> {
        let cpk = RustCoinPublicKey::try_from(coin_public_key)?;
        let epk = RustEncPublicKey::try_from(encryption_public_key)?;
        Ok(Arc::new(Self {
            inner: Arc::new(rt::facade_wallet::FacadeWalletProvider::new(cpk, epk)),
        }))
    }

    /// All-zero keys — convenient default for tests that drive
    /// stateless contracts (no coin outputs, no encryption addressing).
    #[uniffi::constructor]
    pub fn stateless_zero_keys() -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(rt::facade_wallet::FacadeWalletProvider::zero_keys()),
        })
    }

    /// Caller's Zswap coin public key (32 bytes).
    pub fn coin_public_key(&self) -> CoinPublicKey {
        use moonproof_contracts::providers::WalletProvider;
        self.inner.coin_public_key().into()
    }

    /// Caller's Zswap encryption public key (32 bytes).
    pub fn encryption_public_key(&self) -> EncPublicKey {
        use moonproof_contracts::providers::WalletProvider;
        self.inner.encryption_public_key().into()
    }
}

/// Midnight node tx-submission provider.
#[derive(uniffi::Object)]
pub struct MidnightProvider {
    pub(crate) inner: Arc<dyn moonproof_contracts::providers::MidnightProvider>,
}

#[uniffi::export]
impl MidnightProvider {
    /// Wrap a host-implemented [`MidnightProviderDelegate`].
    #[uniffi::constructor]
    pub fn from_delegate(delegate: std::sync::Arc<dyn MidnightProviderDelegate>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(MidnightProviderAdapter::new(delegate)),
        })
    }

    /// Submit txs via the given [`NodeClient`] (Polkadot transport).
    /// Default lifecycle wait stage is [`SubmissionStage::InBlock`].
    #[uniffi::constructor]
    pub fn node_client(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        client: Arc<NodeClient>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(rt::node_client_midnight::NodeClientMidnightProvider::new(
                client.inner(),
            )),
        })
    }

    /// Submit txs via the given [`NodeClient`] with an explicit
    /// lifecycle stage to wait for — `Submitted` for quicker acks,
    /// `Finalized` for stronger finality.
    #[uniffi::constructor]
    pub fn node_client_with_wait(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        client: Arc<NodeClient>,
        stage: SubmissionStage,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(
                rt::node_client_midnight::NodeClientMidnightProvider::new(client.inner())
                    .with_wait_stage(stage.into()),
            ),
        })
    }
}

/// Public-data provider — read-only chain queries + watch helpers.
#[derive(uniffi::Object)]
pub struct PublicDataProvider {
    pub(crate) inner: Arc<dyn moonproof_contracts::providers::PublicDataProvider>,
}

#[uniffi::export]
impl PublicDataProvider {
    /// Wrap a host-implemented [`PublicDataProviderDelegate`].
    #[uniffi::constructor]
    pub fn from_delegate(delegate: std::sync::Arc<dyn PublicDataProviderDelegate>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(PublicDataProviderAdapter::new(delegate)),
        })
    }

    /// Midnight-indexer-backed provider. `base_url` is `http://host:port`
    /// (auto-suffixed with `/api/v4/graphql`) or a full GraphQL URL.
    #[uniffi::constructor]
    pub fn indexer(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        base_url: String,
    ) -> Result<Arc<Self>, IndexerError> {
        let provider =
            rt::indexer_public_data::IndexerPublicDataProvider::new(&base_url).map_err(|e| {
                IndexerError::Http {
                    details: e.to_string(),
                }
            })?;
        Ok(Arc::new(Self {
            inner: Arc::new(provider),
        }))
    }

    /// Indexer-backed provider with overridden `watch_for_*` poll
    /// interval. Default is one second; tests typically tighten this.
    #[uniffi::constructor]
    pub fn indexer_with_poll_interval_ms(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        base_url: String,
        interval_ms: u64,
    ) -> Result<Arc<Self>, IndexerError> {
        let provider = rt::indexer_public_data::IndexerPublicDataProvider::new(&base_url)
            .map_err(|e| IndexerError::Http {
                details: e.to_string(),
            })?
            .with_poll_interval(std::time::Duration::from_millis(interval_ms));
        Ok(Arc::new(Self {
            inner: Arc::new(provider),
        }))
    }
}

/// Per-`PrivateStateId` state + per-contract-address signing-key store.
#[derive(uniffi::Object)]
pub struct PrivateStateProvider {
    pub(crate) inner: Arc<dyn moonproof_contracts::providers::PrivateStateProvider>,
}

#[uniffi::export]
impl PrivateStateProvider {
    /// Wrap a host-implemented [`PrivateStateProviderDelegate`].
    #[uniffi::constructor]
    pub fn from_delegate(delegate: std::sync::Arc<dyn PrivateStateProviderDelegate>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(PrivateStateProviderAdapter::new(delegate)),
        })
    }

    /// Thread-safe `HashMap`-backed in-memory store. Suitable for tests
    /// + short-lived processes; use a host-callback-backed persistent
    /// store for production.
    #[uniffi::constructor]
    pub fn in_memory() -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(rt::in_memory_private_state::InMemoryPrivateStateProvider::new()),
        })
    }
}

/// ZK-config provider — resolves ZK artifacts (`zkir`, prover key,
/// verifier key) per circuit id.
#[derive(uniffi::Object)]
pub struct ZkConfigProvider {
    pub(crate) inner: Arc<dyn moonproof_contracts::providers::ZkConfigProvider>,
    root: Option<String>,
}

#[uniffi::export]
impl ZkConfigProvider {
    /// Wrap a host-implemented [`ZkConfigProviderDelegate`].
    #[uniffi::constructor]
    pub fn from_delegate(delegate: std::sync::Arc<dyn ZkConfigProviderDelegate>) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(ZkConfigProviderAdapter::new(delegate)),
            root: None,
        })
    }

    /// Filesystem-backed provider — reads `compactc` artifacts from
    /// `<root>/zkir/<circuit>.bzkir`,
    /// `<root>/keys/<circuit>.{prover,verifier}`.
    #[uniffi::constructor]
    pub fn filesystem(root: String) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(rt::fs_zk_config::FileSystemZkConfigProvider::new(
                std::path::PathBuf::from(root.clone()),
            )),
            root: Some(root),
        })
    }

    /// The root directory a filesystem-backed provider reads from;
    /// `None` for delegate-backed providers.
    pub fn root(&self) -> Option<String> {
        self.root.clone()
    }
}

/// Optional logger — host-attachable observability sink.
#[derive(uniffi::Object)]
pub struct LoggerProvider {
    pub(crate) inner: Arc<dyn moonproof_contracts::providers::LoggerProvider>,
}

#[uniffi::export]
impl LoggerProvider {
    /// Wrap a host-implemented [`crate::types::LoggerProviderDelegate`].
    #[uniffi::constructor]
    pub fn from_delegate(
        delegate: std::sync::Arc<dyn crate::types::LoggerProviderDelegate>,
    ) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(crate::types::LoggerProviderAdapter::new(delegate)),
        })
    }
}

// =============================================================================
// ContractProviders bundle Object.
// =============================================================================

/// Set of providers needed for transaction construction and
/// submission. Mirrors [`moonproof_runtime::ContractProviders`]; the
/// FFI form holds the bundle constructed once at
/// build time so the entry-point free functions can accept it cheaply.
#[derive(uniffi::Object)]
pub struct ContractProviders {
    pub(crate) inner: Arc<RustContractProviders>,
}

impl ContractProviders {
    /// Wrap an already-constructed runtime bundle. Used by
    /// [`crate::builtin_providers::ContractProvidersBuilder`]
    /// to materialize the FFI Object once every slot is filled.
    pub(crate) fn from_runtime(bundle: RustContractProviders) -> Self {
        Self {
            inner: Arc::new(bundle),
        }
    }
}

#[uniffi::export]
impl ContractProviders {
    // -------------------------------------------------------------------
    // Capability accessors
    //
    // Pull a single slot off the bundle. Hand the returned provider to
    // a free function that declares only the capabilities it needs.
    // -------------------------------------------------------------------

    /// Pull the proof slot off this bundle.
    pub fn proof(&self) -> Arc<ProofProvider> {
        Arc::new(ProofProvider {
            inner: self.inner.proof.clone(),
        })
    }

    /// Pull the wallet slot off this bundle.
    pub fn wallet(&self) -> Arc<WalletProvider> {
        Arc::new(WalletProvider {
            inner: self.inner.wallet.clone(),
        })
    }

    /// Pull the midnight (tx-submission) slot off this bundle.
    pub fn midnight(&self) -> Arc<MidnightProvider> {
        Arc::new(MidnightProvider {
            inner: self.inner.midnight.clone(),
        })
    }

    /// Pull the public-data (chain-query) slot off this bundle.
    pub fn public_data(&self) -> Arc<PublicDataProvider> {
        Arc::new(PublicDataProvider {
            inner: self.inner.public_data.clone(),
        })
    }

    /// Pull the private-state slot off this bundle.
    pub fn private_state(&self) -> Arc<PrivateStateProvider> {
        Arc::new(PrivateStateProvider {
            inner: self.inner.private_state.clone(),
        })
    }

    /// Pull the ZK-config slot off this bundle.
    pub fn zk_config(&self) -> Arc<ZkConfigProvider> {
        Arc::new(ZkConfigProvider {
            inner: self.inner.zk_config.clone(),
            root: None,
        })
    }

    /// Pull the optional logger slot off this bundle, if attached.
    pub fn logger(&self) -> Option<Arc<LoggerProvider>> {
        self.inner
            .logger
            .clone()
            .map(|inner| Arc::new(LoggerProvider { inner }))
    }

    /// Pull the optional contract-module slot off this bundle, if
    /// attached.
    pub fn contract_modules(&self) -> Option<Arc<crate::contract_modules::ContractModuleProvider>> {
        self.inner
            .contract_modules
            .clone()
            .map(|inner| Arc::new(crate::contract_modules::ContractModuleProvider { inner }))
    }
}

// =============================================================================
// Capability-sliced FFI free functions
//
// Demonstrate that hosts can hand a function only the slots it needs
// (rather than the full six-slot bag). Test mocks fill only those
// slots; everything else can be a no-op stub.
// =============================================================================

/// Query the on-chain contract state at `address` via a single
/// [`PublicDataProvider`] handle. Demonstrates capability slicing —
/// no other provider slot is touched.
#[uniffi::export(async_runtime = "tokio")]
pub async fn query_contract_state_via(
    public_data: Arc<PublicDataProvider>,
    address: ContractAddressBytes,
) -> Result<Option<ContractStateBytes>, RuntimeError> {
    let addr = address.into_rust().map_err(RuntimeError::from)?;
    match public_data
        .inner
        .query_contract_state(&addr, None)
        .await
        .map_err(RuntimeError::from)?
    {
        None => Ok(None),
        Some(state) => Ok(Some(
            ContractStateBytes::from_rust(&state).map_err(RuntimeError::from)?,
        )),
    }
}
