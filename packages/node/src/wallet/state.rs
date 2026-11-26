//! Wallet sub-state machines — `ShieldedState`, `UnshieldedState`,
//! `DustState`, `FacadeState`.
//!
//! Each state machine is wrapped in a `Mutex<RustState>` and exposes
//! its core read/mutate methods plus the chain-event applicators that
//! drive sync.

use std::sync::Mutex;

use moonproof_macros::js_export;
use moonproof_wallet::ProtocolVersion as RustProtocolVersion;
use moonproof_wallet::dust::{
    DustState as RustDustState, SyncProgressUpdate as RustDustProgressUpdate,
};
use moonproof_wallet::facade::{
    FacadeState as RustFacadeState, FacadeSyncProgress as RustFacadeSyncProgress,
};
use moonproof_wallet::shielded::ShieldedState as RustShieldedState;
use moonproof_wallet::unshielded::{
    UnshieldedState as RustUnshieldedState, UnshieldedUpdate as RustUnshieldedUpdate,
    UnshieldedUtxo as RustUnshieldedUtxo, UpdateStatus as RustUpdateStatus, UtxoId as RustUtxoId,
    UtxoMeta as RustUtxoMeta, UtxoWithMeta as RustUtxoWithMeta,
};

use crate::js::{JsBytes, JsError, Result, err};
use crate::wallet::abstractions::{NetworkId, ProtocolVersion, SyncProgress};
use crate::wallet::midnight_keys::{DustParameters, DustPublicKey, DustSecretKey, ZswapSecretKeys};
use crate::wallet::types::TokenType;

fn bytes32(name: &str, v: &[u8]) -> Result<[u8; 32]> {
    <[u8; 32]>::try_from(v).map_err(|_| err(format!("{name}: expected 32 bytes, got {}", v.len())))
}

fn count(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| err(format!("count {n} past u32::MAX")))
}

// ============================================================================
// UpdateStatus + UnshieldedUpdate (shared with the unshielded state)
// ============================================================================

#[js_export]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateStatus {
    Success,
    Failure,
    PartialSuccess,
}

impl From<UpdateStatus> for RustUpdateStatus {
    fn from(v: UpdateStatus) -> Self {
        match v {
            UpdateStatus::Success => RustUpdateStatus::Success,
            UpdateStatus::Failure => RustUpdateStatus::Failure,
            UpdateStatus::PartialSuccess => RustUpdateStatus::PartialSuccess,
        }
    }
}

impl From<RustUpdateStatus> for UpdateStatus {
    fn from(v: RustUpdateStatus) -> Self {
        match v {
            RustUpdateStatus::Success => UpdateStatus::Success,
            RustUpdateStatus::Failure => UpdateStatus::Failure,
            RustUpdateStatus::PartialSuccess => UpdateStatus::PartialSuccess,
        }
    }
}

#[js_export(object)]
pub struct UtxoId {
    /// 32-byte intent hash.
    pub intent_hash: JsBytes,
    pub output_no: u32,
}

impl TryFrom<UtxoId> for RustUtxoId {
    type Error = JsError;
    fn try_from(v: UtxoId) -> Result<Self> {
        Ok(RustUtxoId::new(
            bytes32("UtxoId.intent_hash", &v.intent_hash)?,
            v.output_no,
        ))
    }
}

impl From<RustUtxoId> for UtxoId {
    fn from(v: RustUtxoId) -> Self {
        Self {
            intent_hash: JsBytes::from(v.intent_hash.to_vec()),
            output_no: v.output_no,
        }
    }
}

#[js_export(object)]
pub struct UnshieldedUtxo {
    pub id: UtxoId,
    /// Decimal-string `u128`.
    pub value: String,
    pub token_type: TokenType,
    /// 32-byte owner-bytes.
    pub owner: JsBytes,
}

impl TryFrom<UnshieldedUtxo> for RustUnshieldedUtxo {
    type Error = JsError;
    fn try_from(v: UnshieldedUtxo) -> Result<Self> {
        let value: u128 = v
            .value
            .parse()
            .map_err(|e| err(format!("UnshieldedUtxo.value: {e}")))?;
        Ok(RustUnshieldedUtxo::new(
            v.id.try_into()?,
            value,
            v.token_type.into(),
            bytes32("UnshieldedUtxo.owner", &v.owner)?,
        ))
    }
}

impl From<RustUnshieldedUtxo> for UnshieldedUtxo {
    fn from(v: RustUnshieldedUtxo) -> Self {
        Self {
            id: v.id.into(),
            value: v.value.to_string(),
            token_type: v.token_type.into(),
            owner: JsBytes::from(v.owner.to_vec()),
        }
    }
}

#[js_export(object)]
#[derive(Clone, Copy)]
pub struct UtxoMeta {
    pub ctime: i64,
    pub registered_for_dust_generation: bool,
}

impl From<UtxoMeta> for RustUtxoMeta {
    fn from(v: UtxoMeta) -> Self {
        RustUtxoMeta::new(v.ctime, v.registered_for_dust_generation)
    }
}

impl From<RustUtxoMeta> for UtxoMeta {
    fn from(v: RustUtxoMeta) -> Self {
        Self {
            ctime: v.ctime,
            registered_for_dust_generation: v.registered_for_dust_generation,
        }
    }
}

#[js_export(object)]
pub struct UtxoWithMeta {
    pub utxo: UnshieldedUtxo,
    pub meta: UtxoMeta,
}

impl TryFrom<UtxoWithMeta> for RustUtxoWithMeta {
    type Error = JsError;
    fn try_from(v: UtxoWithMeta) -> Result<Self> {
        Ok(RustUtxoWithMeta::new(v.utxo.try_into()?, v.meta.into()))
    }
}

impl From<RustUtxoWithMeta> for UtxoWithMeta {
    fn from(v: RustUtxoWithMeta) -> Self {
        Self {
            utxo: v.utxo.into(),
            meta: v.meta.into(),
        }
    }
}

#[js_export(object)]
pub struct UnshieldedUpdate {
    pub created_utxos: Vec<UtxoWithMeta>,
    pub spent_utxos: Vec<UtxoWithMeta>,
    pub status: UpdateStatus,
}

impl TryFrom<UnshieldedUpdate> for RustUnshieldedUpdate {
    type Error = JsError;
    fn try_from(v: UnshieldedUpdate) -> Result<Self> {
        Ok(RustUnshieldedUpdate {
            created_utxos: v
                .created_utxos
                .into_iter()
                .map(RustUtxoWithMeta::try_from)
                .collect::<Result<_>>()?,
            spent_utxos: v
                .spent_utxos
                .into_iter()
                .map(RustUtxoWithMeta::try_from)
                .collect::<Result<_>>()?,
            status: v.status.into(),
        })
    }
}

#[js_export(object)]
#[derive(Clone)]
pub struct BalanceSummary {
    /// Decimal-string `Amount`.
    pub available: String,
    pub pending: String,
}

impl From<moonproof_wallet::BalanceSummary> for BalanceSummary {
    fn from(v: moonproof_wallet::BalanceSummary) -> Self {
        Self {
            available: v.available.to_string(),
            pending: v.pending.to_string(),
        }
    }
}

// ============================================================================
// ShieldedState
// ============================================================================

#[js_export]
pub struct ShieldedState {
    pub(crate) inner: Mutex<RustShieldedState>,
}

impl ShieldedState {
    pub(crate) fn snapshot(&self) -> RustShieldedState {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn from_inner(inner: RustShieldedState) -> Self {
        Self {
            inner: Mutex::new(inner),
        }
    }

    fn read<R, F: FnOnce(&RustShieldedState) -> R>(&self, f: F) -> R {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&g)
    }

    fn mutate<F: FnOnce(RustShieldedState) -> RustShieldedState>(&self, f: F) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next = f(g.clone());
        *g = next;
    }
}

#[js_export]
impl ShieldedState {
    /// Empty state bound to the given secret keys + network.
    #[js_export(factory)]
    pub fn init_empty(secret_keys: &ZswapSecretKeys, network_id: NetworkId) -> Self {
        Self::from_inner(RustShieldedState::init_empty(
            &secret_keys.inner,
            network_id.into(),
        ))
    }

    #[js_export]
    pub fn pending_spend_count(&self) -> Result<u32> {
        count(self.read(RustShieldedState::pending_spend_count))
    }

    #[js_export]
    pub fn pending_output_count(&self) -> Result<u32> {
        count(self.read(RustShieldedState::pending_output_count))
    }

    #[js_export]
    pub fn coin_count(&self) -> Result<u32> {
        count(self.read(RustShieldedState::coin_count))
    }

    #[js_export]
    pub fn network_id(&self) -> NetworkId {
        self.read(|s| s.network_id().clone().into())
    }

    #[js_export]
    pub fn progress(&self) -> SyncProgress {
        self.read(|s| s.progress().into())
    }

    #[js_export]
    pub fn protocol_version(&self) -> ProtocolVersion {
        self.read(|s| s.protocol_version().into())
    }

    #[js_export]
    pub fn set_protocol_version(&self, v: ProtocolVersion) -> Result<()> {
        let r: RustProtocolVersion = v.try_into()?;
        self.mutate(|s| s.with_protocol_version(r));
        Ok(())
    }

    /// Apply a progress update — `None` fields are kept as-is.
    #[js_export]
    pub fn with_progress_update(
        &self,
        applied_index: Option<String>,
        highest_relevant_wallet_index: Option<String>,
        highest_index: Option<String>,
        highest_relevant_index: Option<String>,
        is_connected: Option<bool>,
    ) -> Result<()> {
        fn parse_idx(name: &str, v: Option<String>) -> Result<Option<u64>> {
            v.map(|s| s.parse().map_err(|e| err(format!("{name}: {e}"))))
                .transpose()
        }
        let a = parse_idx("applied_index", applied_index)?;
        let h_w = parse_idx(
            "highest_relevant_wallet_index",
            highest_relevant_wallet_index,
        )?;
        let h = parse_idx("highest_index", highest_index)?;
        let h_r = parse_idx("highest_relevant_index", highest_relevant_index)?;
        self.mutate(|s| s.with_progress_update(a, h_w, h, h_r, is_connected));
        Ok(())
    }
}

// ============================================================================
// UnshieldedState
// ============================================================================

#[js_export]
pub struct UnshieldedState {
    pub(crate) inner: Mutex<RustUnshieldedState>,
}

impl UnshieldedState {
    pub(crate) fn snapshot(&self) -> RustUnshieldedState {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn read<R, F: FnOnce(&RustUnshieldedState) -> R>(&self, f: F) -> R {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&g)
    }

    fn replace<F: FnOnce(RustUnshieldedState) -> Result<RustUnshieldedState>>(
        &self,
        f: F,
    ) -> Result<()> {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next = f(std::mem::take(&mut *g))?;
        *g = next;
        Ok(())
    }
}

#[js_export]
impl UnshieldedState {
    #[js_export(factory)]
    pub fn empty() -> Self {
        Self {
            inner: Mutex::new(RustUnshieldedState::empty()),
        }
    }

    /// Rebuild a state from externally-persisted available + pending arrays.
    #[js_export(factory)]
    pub fn restore(available: Vec<UtxoWithMeta>, pending: Vec<UtxoWithMeta>) -> Result<Self> {
        let avail: Vec<RustUtxoWithMeta> = available
            .into_iter()
            .map(RustUtxoWithMeta::try_from)
            .collect::<Result<_>>()?;
        let pend: Vec<RustUtxoWithMeta> = pending
            .into_iter()
            .map(RustUtxoWithMeta::try_from)
            .collect::<Result<_>>()?;
        Ok(Self {
            inner: Mutex::new(RustUnshieldedState::restore(avail, pend)),
        })
    }

    #[js_export]
    pub fn available(&self) -> Vec<UtxoWithMeta> {
        self.read(|s| s.available().cloned().map(UtxoWithMeta::from).collect())
    }

    #[js_export]
    pub fn pending(&self) -> Vec<UtxoWithMeta> {
        self.read(|s| s.pending().cloned().map(UtxoWithMeta::from).collect())
    }

    #[js_export]
    pub fn has_available(&self, id: UtxoId) -> Result<bool> {
        let id: RustUtxoId = id.try_into()?;
        Ok(self.read(|s| s.has_available(&id)))
    }

    #[js_export]
    pub fn has_pending(&self, id: UtxoId) -> Result<bool> {
        let id: RustUtxoId = id.try_into()?;
        Ok(self.read(|s| s.has_pending(&id)))
    }

    #[js_export]
    pub fn available_len(&self) -> Result<u32> {
        count(self.read(RustUnshieldedState::available_len))
    }

    #[js_export]
    pub fn pending_len(&self) -> Result<u32> {
        count(self.read(RustUnshieldedState::pending_len))
    }

    #[js_export]
    pub fn available_balance(&self, token: TokenType) -> String {
        self.read(|s| s.available_balance(&token.into()).to_string())
    }

    #[js_export]
    pub fn pending_balance(&self, token: TokenType) -> String {
        self.read(|s| s.pending_balance(&token.into()).to_string())
    }

    #[js_export]
    pub fn balance_for(&self, token: TokenType) -> BalanceSummary {
        self.read(|s| s.balance_for(&token.into()).into())
    }

    /// Move a UTXO from `available` to `pending`. Errors if it isn't
    /// currently available.
    #[js_export]
    pub fn spend(&self, utxo: UtxoWithMeta) -> Result<()> {
        let utxo: RustUtxoWithMeta = utxo.try_into()?;
        self.replace(|s| s.spend(&utxo).map_err(err))
    }

    /// Spend by raw UTXO id.
    #[js_export]
    pub fn spend_by_id(&self, id: UtxoId) -> Result<()> {
        let id: RustUtxoId = id.try_into()?;
        self.replace(|s| s.spend_by_id(id).map_err(err))
    }

    /// Restore a pending UTXO back to `available`. No-op if not pending.
    #[js_export]
    pub fn rollback_spend(&self, utxo: UtxoWithMeta) -> Result<()> {
        let utxo: RustUtxoWithMeta = utxo.try_into()?;
        self.replace(|s| Ok(s.rollback_spend(&utxo)))
    }

    #[js_export]
    pub fn rollback_spend_by_id(&self, id: UtxoId) -> Result<()> {
        let id: RustUtxoId = id.try_into()?;
        self.replace(|s| Ok(s.rollback_spend_by_id(id)))
    }

    /// Apply a confirmed chain update (Success / `PartialSuccess` only).
    #[js_export]
    pub fn apply_update(&self, update: UnshieldedUpdate) -> Result<()> {
        let upd: RustUnshieldedUpdate = update.try_into()?;
        self.replace(|s| s.apply_update(&upd).map_err(err))
    }

    /// Apply a chain-reported `Failure` — restores spent UTXOs.
    #[js_export]
    pub fn apply_failed_update(&self, update: UnshieldedUpdate) -> Result<()> {
        let upd: RustUnshieldedUpdate = update.try_into()?;
        self.replace(|s| s.apply_failed_update(&upd).map_err(err))
    }
}

// ============================================================================
// DustState
// ============================================================================

#[js_export]
pub struct DustState {
    pub(crate) inner: Mutex<RustDustState>,
}

impl DustState {
    pub(crate) fn snapshot(&self) -> RustDustState {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn read<R, F: FnOnce(&RustDustState) -> R>(&self, f: F) -> R {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&g)
    }

    fn mutate<F: FnOnce(RustDustState) -> RustDustState>(&self, f: F) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next = f(g.clone());
        *g = next;
    }
}

#[js_export]
impl DustState {
    #[js_export(factory)]
    pub fn init_empty(
        parameters: &DustParameters,
        secret_key: &DustSecretKey,
        network_id: NetworkId,
    ) -> Self {
        let st = RustDustState::init_empty(parameters.inner, &secret_key.inner, network_id.into());
        Self {
            inner: Mutex::new(st),
        }
    }

    #[js_export]
    pub fn pending_len(&self) -> Result<u32> {
        count(self.read(RustDustState::pending_len))
    }

    #[js_export]
    pub fn sync_time_seconds(&self) -> i64 {
        self.read(|s| i64::try_from(s.sync_time().to_secs()).unwrap_or(i64::MAX))
    }

    #[js_export]
    pub fn network_id(&self) -> NetworkId {
        self.read(|s| s.network_id().clone().into())
    }

    #[js_export]
    pub fn progress(&self) -> SyncProgress {
        self.read(|s| s.progress().into())
    }

    #[js_export]
    pub fn protocol_version(&self) -> ProtocolVersion {
        self.read(|s| s.protocol_version().into())
    }

    #[js_export]
    pub fn public_key(&self) -> DustPublicKey {
        self.read(|s| DustPublicKey {
            inner: s.public_key(),
        })
    }

    #[js_export]
    pub fn parameters(&self) -> DustParameters {
        self.read(|s| DustParameters {
            inner: s.parameters(),
        })
    }

    /// Update one or more progress fields in place. Decimal-string
    /// values; `None` leaves the field unchanged.
    #[js_export]
    pub fn update_progress(
        &self,
        applied_index: Option<String>,
        highest_relevant_wallet_index: Option<String>,
        highest_index: Option<String>,
        highest_relevant_index: Option<String>,
        is_connected: Option<bool>,
    ) -> Result<()> {
        let mut upd = RustDustProgressUpdate::new();
        if let Some(s) = applied_index {
            upd =
                upd.with_applied_index(s.parse().map_err(|e| err(format!("applied_index: {e}")))?);
        }
        if let Some(s) = highest_relevant_wallet_index {
            upd = upd.with_highest_relevant_wallet_index(
                s.parse()
                    .map_err(|e| err(format!("highest_relevant_wallet_index: {e}")))?,
            );
        }
        if let Some(s) = highest_index {
            upd.highest_index = Some(s.parse().map_err(|e| err(format!("highest_index: {e}")))?);
        }
        if let Some(s) = highest_relevant_index {
            upd.highest_relevant_index = Some(
                s.parse()
                    .map_err(|e| err(format!("highest_relevant_index: {e}")))?,
            );
        }
        if let Some(b) = is_connected {
            upd = upd.with_is_connected(b);
        }
        self.mutate(|s| s.update_progress(upd));
        Ok(())
    }

    #[js_export]
    pub fn set_protocol_version(&self, v: ProtocolVersion) -> Result<()> {
        let r: RustProtocolVersion = v.try_into()?;
        self.mutate(|s| s.with_protocol_version(r));
        Ok(())
    }
}

// ============================================================================
// FacadeState — composition over the three sub-wallets.
// ============================================================================

#[js_export(object)]
#[derive(Clone)]
pub struct FacadeSyncProgress {
    pub shielded: SyncProgress,
    pub unshielded: SyncProgress,
    pub dust: SyncProgress,
}

impl From<RustFacadeSyncProgress> for FacadeSyncProgress {
    fn from(v: RustFacadeSyncProgress) -> Self {
        Self {
            shielded: v.shielded.into(),
            unshielded: v.unshielded.into(),
            dust: v.dust.into(),
        }
    }
}

#[js_export]
pub struct FacadeState {
    pub(crate) inner: Mutex<RustFacadeState>,
}

impl FacadeState {
    fn read<R, F: FnOnce(&RustFacadeState) -> R>(&self, f: F) -> R {
        let g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&g)
    }

    fn mutate<F: FnOnce(RustFacadeState) -> RustFacadeState>(&self, f: F) {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next = f(g.clone());
        *g = next;
    }
}

#[js_export]
impl FacadeState {
    /// Construct from existing sub-wallet handles. The sub-wallet
    /// states' current snapshots are copied into the facade.
    #[js_export(factory)]
    pub fn new(
        shielded: &ShieldedState,
        unshielded: &UnshieldedState,
        dust: &DustState,
        network_id: NetworkId,
    ) -> Self {
        let st = RustFacadeState::new(
            shielded.snapshot(),
            unshielded.snapshot(),
            dust.snapshot(),
            network_id.into(),
        );
        Self {
            inner: Mutex::new(st),
        }
    }

    #[js_export]
    pub fn network_id(&self) -> NetworkId {
        self.read(|s| s.network_id().clone().into())
    }

    #[js_export]
    pub fn protocol_version(&self) -> ProtocolVersion {
        self.read(|s| s.protocol_version().into())
    }

    #[js_export]
    pub fn unshielded_progress(&self) -> SyncProgress {
        self.read(|s| s.unshielded_progress().into())
    }

    #[js_export]
    pub fn progress(&self) -> FacadeSyncProgress {
        self.read(|s| s.progress().into())
    }

    #[js_export]
    pub fn is_synced(&self) -> bool {
        self.read(RustFacadeState::is_synced)
    }

    #[js_export]
    pub fn set_protocol_version(&self, v: ProtocolVersion) -> Result<()> {
        let r: RustProtocolVersion = v.try_into()?;
        self.mutate(|s| s.with_protocol_version(r));
        Ok(())
    }

    #[js_export]
    pub fn set_unshielded_progress(&self, progress: SyncProgress) -> Result<()> {
        let r = progress.try_into()?;
        self.mutate(|s| s.with_unshielded_progress(r));
        Ok(())
    }
}

// ============================================================================
// FacadeSyncProgress aggregate predicates.
// ============================================================================

#[js_export]
pub fn facade_progress_is_connected(progress: FacadeSyncProgress) -> Result<bool> {
    let p = build_rust_progress(progress)?;
    Ok(p.is_connected())
}

#[js_export]
pub fn facade_progress_is_strictly_complete(progress: FacadeSyncProgress) -> Result<bool> {
    let p = build_rust_progress(progress)?;
    Ok(p.is_strictly_complete())
}

#[js_export]
pub fn facade_progress_is_complete_within(
    progress: FacadeSyncProgress,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    max_gap: String,
) -> Result<bool> {
    let p = build_rust_progress(progress)?;
    let gap: u64 = max_gap.parse().map_err(|e| err(format!("max_gap: {e}")))?;
    Ok(p.is_complete_within(gap))
}

#[js_export]
pub fn facade_progress_min_applied_index(progress: FacadeSyncProgress) -> Result<String> {
    let p = build_rust_progress(progress)?;
    Ok(p.min_applied_index().to_string())
}

#[js_export]
pub fn facade_progress_max_highest_index(progress: FacadeSyncProgress) -> Result<String> {
    let p = build_rust_progress(progress)?;
    Ok(p.max_highest_index().to_string())
}

fn build_rust_progress(p: FacadeSyncProgress) -> Result<RustFacadeSyncProgress> {
    use moonproof_wallet::SyncProgress as RustSyncProgress;
    Ok(RustFacadeSyncProgress {
        shielded: RustSyncProgress::try_from(p.shielded)?,
        unshielded: RustSyncProgress::try_from(p.unshielded)?,
        dust: RustSyncProgress::try_from(p.dust)?,
    })
}
