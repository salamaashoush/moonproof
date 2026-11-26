//! Unshielded (public) sub-wallet — `UnshieldedState`, the UTXO state
//! machine + balance summaries + transfer recipe builder.
//!
//! The Rust [`moonproof_wallet::UnshieldedState`] uses
//! consume-and-return semantics (`fn spend(self, ...) -> Result<Self>`)
//! because the wallet crate prefers value-style state transitions.
//! `UniFFI` Object methods take `&self`, so this module wraps the state
//! in a `Mutex` and exposes mutation as in-place operations on the
//! handle. Hosts always work with one logical state per `Arc<UnshieldedState>`.
//!
//! `u128` values (UTXO `value`, balance summaries) are surfaced as
//! decimal strings — `UniFFI` does not support 128-bit integers across
//! every binding, so the wallet's wire-shape convention (decimal
//! strings) extends here. `[u8; 32]` slots (intent hashes, owner
//! addresses) are surfaced as `Vec<u8>` of length 32; constructors
//! reject any other length with `WalletError::Serialization`.

use std::sync::{Arc, Mutex};

use moonproof_wallet::{
    build_transfer_recipe as rust_build_transfer_recipe, BalanceSummary as RustBalanceSummary,
    TransferRecipe as RustTransferRecipe, UnshieldedOutputSpec as RustUnshieldedOutputSpec,
    UnshieldedState as RustUnshieldedState, UnshieldedTransfer as RustUnshieldedTransfer,
    UnshieldedUpdate as RustUnshieldedUpdate, UnshieldedUtxo as RustUnshieldedUtxo,
    UpdateStatus as RustUpdateStatus, UtxoId as RustUtxoId, UtxoMeta as RustUtxoMeta,
    UtxoWithMeta as RustUtxoWithMeta,
};

use crate::error::WalletError;
use crate::wallet::types::{TokenType, TransactionCostModel};

// ---------------------------------------------------------------------------
// Helper: 32-byte field round-trip with bounds-checked errors.
// ---------------------------------------------------------------------------

fn bytes32(name: &str, v: &[u8]) -> Result<[u8; 32], WalletError> {
    <[u8; 32]>::try_from(v).map_err(|_| WalletError::Serialization {
        details: format!("{name}: expected 32 bytes, got {}", v.len()),
    })
}

// ---------------------------------------------------------------------------
// UtxoId — (intent_hash, output_no).
// ---------------------------------------------------------------------------

/// Identity for an unshielded UTXO. Together (`intent_hash`,
/// `output_no`) uniquely names a UTXO on the chain.
#[derive(Clone, uniffi::Record)]
pub struct UtxoId {
    /// 32-byte intent hash (the producing tx's intent commitment).
    pub intent_hash: Vec<u8>,
    pub output_no: u32,
}

impl TryFrom<UtxoId> for RustUtxoId {
    type Error = WalletError;
    fn try_from(v: UtxoId) -> Result<Self, Self::Error> {
        Ok(RustUtxoId::new(
            bytes32("UtxoId.intent_hash", &v.intent_hash)?,
            v.output_no,
        ))
    }
}

impl From<RustUtxoId> for UtxoId {
    fn from(v: RustUtxoId) -> Self {
        Self {
            intent_hash: v.intent_hash.to_vec(),
            output_no: v.output_no,
        }
    }
}

// ---------------------------------------------------------------------------
// UnshieldedUtxo — on-chain UTXO shape.
// ---------------------------------------------------------------------------

/// Unshielded UTXO as it appears on chain. `value` is decimal-string
/// `u128`; `owner` is 32 bytes.
#[derive(Clone, uniffi::Record)]
pub struct UnshieldedUtxo {
    pub id: UtxoId,
    pub value: String,
    pub token_type: Arc<TokenType>,
    pub owner: Vec<u8>,
}

impl TryFrom<UnshieldedUtxo> for RustUnshieldedUtxo {
    type Error = WalletError;
    fn try_from(v: UnshieldedUtxo) -> Result<Self, Self::Error> {
        let value = v
            .value
            .parse::<u128>()
            .map_err(|e| WalletError::InvalidAmount {
                details: format!("UnshieldedUtxo.value: {e}"),
            })?;
        Ok(RustUnshieldedUtxo::new(
            v.id.try_into()?,
            value,
            v.token_type.rust(),
            bytes32("UnshieldedUtxo.owner", &v.owner)?,
        ))
    }
}

impl From<RustUnshieldedUtxo> for UnshieldedUtxo {
    fn from(v: RustUnshieldedUtxo) -> Self {
        Self {
            id: v.id.into(),
            value: v.value.to_string(),
            token_type: TokenType::from_rust(v.token_type),
            owner: v.owner.to_vec(),
        }
    }
}

// ---------------------------------------------------------------------------
// UtxoMeta + UtxoWithMeta.
// ---------------------------------------------------------------------------

#[derive(Clone, uniffi::Record)]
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

#[derive(Clone, uniffi::Record)]
pub struct UtxoWithMeta {
    pub utxo: UnshieldedUtxo,
    pub meta: UtxoMeta,
}

impl TryFrom<UtxoWithMeta> for RustUtxoWithMeta {
    type Error = WalletError;
    fn try_from(v: UtxoWithMeta) -> Result<Self, Self::Error> {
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

// ---------------------------------------------------------------------------
// UpdateStatus + UnshieldedUpdate.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, uniffi::Enum)]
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

#[derive(Clone, uniffi::Record)]
pub struct UnshieldedUpdate {
    pub created_utxos: Vec<UtxoWithMeta>,
    pub spent_utxos: Vec<UtxoWithMeta>,
    pub status: UpdateStatus,
}

impl TryFrom<UnshieldedUpdate> for RustUnshieldedUpdate {
    type Error = WalletError;
    fn try_from(v: UnshieldedUpdate) -> Result<Self, Self::Error> {
        Ok(RustUnshieldedUpdate {
            created_utxos: v
                .created_utxos
                .into_iter()
                .map(RustUtxoWithMeta::try_from)
                .collect::<Result<_, _>>()?,
            spent_utxos: v
                .spent_utxos
                .into_iter()
                .map(RustUtxoWithMeta::try_from)
                .collect::<Result<_, _>>()?,
            status: v.status.into(),
        })
    }
}

impl From<RustUnshieldedUpdate> for UnshieldedUpdate {
    fn from(v: RustUnshieldedUpdate) -> Self {
        Self {
            created_utxos: v
                .created_utxos
                .into_iter()
                .map(UtxoWithMeta::from)
                .collect(),
            spent_utxos: v.spent_utxos.into_iter().map(UtxoWithMeta::from).collect(),
            status: v.status.into(),
        }
    }
}

// ---------------------------------------------------------------------------
// BalanceSummary.
// ---------------------------------------------------------------------------

#[derive(Clone, uniffi::Record)]
pub struct BalanceSummary {
    /// Decimal-string `u128`. Confirmed on chain, not yet locally
    /// marked as spent.
    pub available: String,
    /// Decimal-string `u128`. Locally marked as spent (tx broadcast)
    /// but not yet confirmed.
    pub pending: String,
}

impl From<RustBalanceSummary> for BalanceSummary {
    fn from(v: RustBalanceSummary) -> Self {
        Self {
            available: v.available.to_string(),
            pending: v.pending.to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// UnshieldedTransfer + UnshieldedOutputSpec.
// ---------------------------------------------------------------------------

#[derive(Clone, uniffi::Record)]
pub struct UnshieldedTransfer {
    /// Decimal-string `u128`.
    pub amount: String,
    pub token_type: Arc<TokenType>,
    /// 32-byte recipient public-key hash.
    pub recipient: Vec<u8>,
}

impl TryFrom<UnshieldedTransfer> for RustUnshieldedTransfer {
    type Error = WalletError;
    fn try_from(v: UnshieldedTransfer) -> Result<Self, Self::Error> {
        let amount = v
            .amount
            .parse::<u128>()
            .map_err(|e| WalletError::InvalidAmount {
                details: format!("UnshieldedTransfer.amount: {e}"),
            })?;
        Ok(RustUnshieldedTransfer::new(
            amount,
            v.token_type.rust(),
            bytes32("UnshieldedTransfer.recipient", &v.recipient)?,
        ))
    }
}

#[derive(Clone, uniffi::Record)]
pub struct UnshieldedOutputSpec {
    pub value: String,
    pub token_type: Arc<TokenType>,
    pub owner: Vec<u8>,
}

impl From<RustUnshieldedOutputSpec> for UnshieldedOutputSpec {
    fn from(v: RustUnshieldedOutputSpec) -> Self {
        Self {
            value: v.value.to_string(),
            token_type: TokenType::from_rust(v.token_type),
            owner: v.owner.to_vec(),
        }
    }
}

#[derive(Clone, uniffi::Record)]
pub struct TransferRecipe {
    pub inputs: Vec<UtxoWithMeta>,
    pub recipient_outputs: Vec<UnshieldedOutputSpec>,
    pub change_outputs: Vec<UnshieldedOutputSpec>,
}

impl From<RustTransferRecipe> for TransferRecipe {
    fn from(v: RustTransferRecipe) -> Self {
        Self {
            inputs: v.inputs.into_iter().map(UtxoWithMeta::from).collect(),
            recipient_outputs: v
                .recipient_outputs
                .into_iter()
                .map(UnshieldedOutputSpec::from)
                .collect(),
            change_outputs: v
                .change_outputs
                .into_iter()
                .map(UnshieldedOutputSpec::from)
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// UnshieldedState — Mutex-wrapped Object.
// ---------------------------------------------------------------------------

/// Unshielded UTXO state machine handle. Methods mutate the inner
/// state in place; clone the underlying Rust state via
/// [`UnshieldedState::snapshot`] if you need an immutable point-in-time
/// view (e.g. before applying a speculative update).
#[derive(uniffi::Object)]
pub struct UnshieldedState {
    inner: Mutex<RustUnshieldedState>,
}

impl UnshieldedState {
    pub(crate) fn snapshot(&self) -> RustUnshieldedState {
        self.inner
            .lock()
            .expect("UnshieldedState mutex poisoned")
            .clone()
    }

    fn map<R, F>(&self, f: F) -> R
    where
        F: FnOnce(&RustUnshieldedState) -> R,
    {
        let g = self.inner.lock().expect("UnshieldedState mutex poisoned");
        f(&g)
    }

    fn replace<F>(&self, f: F) -> Result<(), WalletError>
    where
        F: FnOnce(RustUnshieldedState) -> Result<RustUnshieldedState, WalletError>,
    {
        let mut g = self.inner.lock().expect("UnshieldedState mutex poisoned");
        let next = f(std::mem::take(&mut *g))?;
        *g = next;
        Ok(())
    }
}

#[uniffi::export]
impl UnshieldedState {
    /// Empty state — no tracked UTXOs.
    #[uniffi::constructor]
    pub fn empty() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(RustUnshieldedState::empty()),
        })
    }

    /// Rebuild a state from externally-persisted available + pending
    /// arrays.
    #[uniffi::constructor]
    pub fn restore(
        available: Vec<UtxoWithMeta>,
        pending: Vec<UtxoWithMeta>,
    ) -> Result<Arc<Self>, WalletError> {
        let avail: Vec<RustUtxoWithMeta> = available
            .into_iter()
            .map(RustUtxoWithMeta::try_from)
            .collect::<Result<_, _>>()?;
        let pend: Vec<RustUtxoWithMeta> = pending
            .into_iter()
            .map(RustUtxoWithMeta::try_from)
            .collect::<Result<_, _>>()?;
        Ok(Arc::new(Self {
            inner: Mutex::new(RustUnshieldedState::restore(avail, pend)),
        }))
    }

    pub fn available(&self) -> Vec<UtxoWithMeta> {
        self.map(|s| s.available().cloned().map(UtxoWithMeta::from).collect())
    }

    pub fn pending(&self) -> Vec<UtxoWithMeta> {
        self.map(|s| s.pending().cloned().map(UtxoWithMeta::from).collect())
    }

    pub fn has_available(&self, id: UtxoId) -> Result<bool, WalletError> {
        let id = RustUtxoId::try_from(id)?;
        Ok(self.map(|s| s.has_available(&id)))
    }

    pub fn has_pending(&self, id: UtxoId) -> Result<bool, WalletError> {
        let id = RustUtxoId::try_from(id)?;
        Ok(self.map(|s| s.has_pending(&id)))
    }

    pub fn available_len(&self) -> u64 {
        self.map(|s| s.available_len() as u64)
    }

    pub fn pending_len(&self) -> u64 {
        self.map(|s| s.pending_len() as u64)
    }

    pub fn available_balance(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Arc<TokenType>,
    ) -> String {
        self.map(|s| s.available_balance(&token.rust()).to_string())
    }

    pub fn pending_balance(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Arc<TokenType>,
    ) -> String {
        self.map(|s| s.pending_balance(&token.rust()).to_string())
    }

    pub fn balance_for(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        token: Arc<TokenType>,
    ) -> BalanceSummary {
        self.map(|s| s.balance_for(&token.rust()).into())
    }

    /// Move a UTXO from `available` to `pending`. Errors if the UTXO
    /// isn't currently available.
    pub fn spend(&self, utxo: UtxoWithMeta) -> Result<(), WalletError> {
        let utxo = RustUtxoWithMeta::try_from(utxo)?;
        self.replace(|s| s.spend(&utxo).map_err(WalletError::from))
    }

    /// Spend by raw UTXO id.
    pub fn spend_by_id(&self, id: UtxoId) -> Result<(), WalletError> {
        let id = RustUtxoId::try_from(id)?;
        self.replace(|s| s.spend_by_id(id).map_err(WalletError::from))
    }

    /// Restore a pending UTXO back to `available`. No-op if the UTXO
    /// isn't currently pending — matches the TS reference's idempotent
    /// rollback semantics.
    pub fn rollback_spend(&self, utxo: UtxoWithMeta) -> Result<(), WalletError> {
        let utxo = RustUtxoWithMeta::try_from(utxo)?;
        self.replace(|s| Ok(s.rollback_spend(&utxo)))
    }

    /// Rollback by id. No-op if not pending.
    pub fn rollback_spend_by_id(&self, id: UtxoId) -> Result<(), WalletError> {
        let id = RustUtxoId::try_from(id)?;
        self.replace(|s| Ok(s.rollback_spend_by_id(id)))
    }

    /// Apply a confirmed chain update. Accepts only `Success` /
    /// `PartialSuccess`.
    pub fn apply_update(&self, update: UnshieldedUpdate) -> Result<(), WalletError> {
        let upd = RustUnshieldedUpdate::try_from(update)?;
        self.replace(|s| s.apply_update(&upd).map_err(WalletError::from))
    }

    /// Apply a chain-reported `Failure`. Restores `spent_utxos` from
    /// `pending` back to `available`.
    pub fn apply_failed_update(&self, update: UnshieldedUpdate) -> Result<(), WalletError> {
        let upd = RustUnshieldedUpdate::try_from(update)?;
        self.replace(|s| s.apply_failed_update(&upd).map_err(WalletError::from))
    }
}

// ---------------------------------------------------------------------------
// Top-level transfer recipe builder.
// ---------------------------------------------------------------------------

/// Build a concrete transfer recipe — UTXO selection, recipient
/// outputs, and change — without producing a ledger Intent.
#[uniffi::export]
pub fn build_unshielded_transfer_recipe(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<UnshieldedState>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    sender_address: Vec<u8>,
    transfers: Vec<UnshieldedTransfer>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    fee_token: Arc<TokenType>,
    cost_model: TransactionCostModel,
) -> Result<TransferRecipe, WalletError> {
    let sender = bytes32("sender_address", &sender_address)?;
    let transfers: Vec<RustUnshieldedTransfer> = transfers
        .into_iter()
        .map(RustUnshieldedTransfer::try_from)
        .collect::<Result<_, _>>()?;
    let cm = cost_model.try_into()?;

    let recipe =
        state.map(|s| rust_build_transfer_recipe(s, sender, &transfers, fee_token.rust(), cm))?;
    Ok(recipe.into())
}
