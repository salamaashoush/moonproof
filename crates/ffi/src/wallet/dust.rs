//! Dust sub-wallet — `DustState` Object plus the wallet-balance
//! projections.
//!
//! Same shape as the shielded sub-wallet: `DustState` is a
//! `Mutex`-wrapped Object; read accessors return primitives;
//! mutators apply progress / protocol-version changes in place.
//!
//! `wallet_balance(time_secs)` is exposed as a free function rather
//! than a method on the state because the wallet's balance projection
//! is parameterized by an explicit time (so callers can ask "what
//! would balance be at T?" without rolling the underlying sync time).

use std::sync::{Arc, Mutex};

use moonproof_ledger::base_crypto::time::Timestamp;
use moonproof_wallet::dust::{wallet_balance as rust_wallet_balance, DustState as RustDustState};
use moonproof_wallet::{NetworkId as RustNetworkId, ProtocolVersion as RustProtocolVersion};

use crate::error::WalletError;
use crate::wallet::abstractions::{NetworkId, ProtocolVersion, SyncProgress};
use crate::wallet::midnight_keys::{DustParameters, DustPublicKey, DustSecretKey};

#[derive(uniffi::Object)]
pub struct DustState {
    inner: Mutex<RustDustState>,
}

impl DustState {
    pub(crate) fn snapshot(&self) -> RustDustState {
        self.inner.lock().expect("DustState mutex poisoned").clone()
    }

    fn read<R, F>(&self, f: F) -> R
    where
        F: FnOnce(&RustDustState) -> R,
    {
        let g = self.inner.lock().expect("DustState mutex poisoned");
        f(&g)
    }

    fn mutate<F>(&self, f: F)
    where
        F: FnOnce(RustDustState) -> RustDustState,
    {
        let mut g = self.inner.lock().expect("DustState mutex poisoned");
        let next = f(g.clone());
        *g = next;
    }

    /// Sibling-module helper: overwrite the inner state. Used by the
    /// facade pipeline to commit a transformed `DustState` back to the
    /// caller-visible Object handle.
    pub(crate) fn replace_inner(&self, next: RustDustState) {
        let mut g = self.inner.lock().expect("DustState mutex poisoned");
        *g = next;
    }
}

#[uniffi::export]
impl DustState {
    /// Empty state bound to a per-network [`DustParameters`] +
    /// secret key + network id.
    #[uniffi::constructor]
    pub fn init_empty(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        parameters: Arc<DustParameters>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        secret_key: Arc<DustSecretKey>,
        network_id: NetworkId,
    ) -> Arc<Self> {
        let st = RustDustState::init_empty(
            parameters.inner,
            &secret_key.inner,
            RustNetworkId::from(network_id),
        );
        Arc::new(Self {
            inner: Mutex::new(st),
        })
    }

    /// Count of locally-pending dust spends.
    pub fn pending_len(&self) -> u64 {
        self.read(|s| s.pending_len() as u64)
    }

    /// Sync time tracked by the underlying ledger state, in seconds
    /// since the UNIX epoch.
    pub fn sync_time_seconds(&self) -> i64 {
        self.read(|s| i64::try_from(s.sync_time().to_secs()).unwrap_or(i64::MAX))
    }

    pub fn network_id(&self) -> NetworkId {
        self.read(|s| s.network_id().clone().into())
    }

    pub fn progress(&self) -> SyncProgress {
        self.read(|s| s.progress().into())
    }

    pub fn protocol_version(&self) -> ProtocolVersion {
        self.read(|s| s.protocol_version().into())
    }

    /// Snapshot of the dust public key.
    pub fn public_key(&self) -> Arc<DustPublicKey> {
        self.read(|s| {
            Arc::new(DustPublicKey {
                inner: s.public_key(),
            })
        })
    }

    /// Snapshot of the dust parameters this state was constructed
    /// with.
    pub fn parameters(&self) -> Arc<DustParameters> {
        self.read(|s| {
            Arc::new(DustParameters {
                inner: s.parameters(),
            })
        })
    }

    /// Update one or more progress fields in place. `None` values
    /// leave the corresponding field unchanged.
    pub fn update_progress(
        &self,
        applied_index: Option<u64>,
        highest_relevant_wallet_index: Option<u64>,
        highest_index: Option<u64>,
        highest_relevant_index: Option<u64>,
        is_connected: Option<bool>,
    ) {
        use moonproof_wallet::dust::SyncProgressUpdate;
        let mut upd = SyncProgressUpdate::new();
        if let Some(v) = applied_index {
            upd = upd.with_applied_index(v);
        }
        if let Some(v) = highest_relevant_wallet_index {
            upd = upd.with_highest_relevant_wallet_index(v);
        }
        if let Some(v) = highest_index {
            upd.highest_index = Some(v);
        }
        if let Some(v) = highest_relevant_index {
            upd.highest_relevant_index = Some(v);
        }
        if let Some(v) = is_connected {
            upd = upd.with_is_connected(v);
        }
        self.mutate(|s| s.update_progress(upd));
    }

    pub fn set_protocol_version(&self, v: ProtocolVersion) {
        self.mutate(|s| s.with_protocol_version(RustProtocolVersion::from(v)));
    }

    /// True if `nullifier_bytes` (a tagged-serialized `DustNullifier`)
    /// is in the local pending-spends set.
    pub fn is_pending(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        nullifier_bytes: Vec<u8>,
    ) -> Result<bool, WalletError> {
        let n: moonproof_ledger::ledger::dust::DustNullifier = moonproof_ledger::serialize::tagged_deserialize(
            &mut nullifier_bytes.as_slice(),
        )
        .map_err(|e| WalletError::Serialization {
            details: format!("DustState.is_pending: deserialize nullifier: {e}"),
        })?;
        Ok(self.read(|s| s.is_pending(&n)))
    }

    /// Apply the chain's "failed" verdict for a transaction whose dust
    /// spends originated from this wallet. `tx_bytes` is a
    /// tagged-serialized
    /// `moonproof_ledger::ledger::structure::Transaction<Signature, ProofMarker,
    ///  PureGeneratorPedersen, InMemoryDB>` — the wire form returned by
    /// the facade's submission pipeline.
    pub fn apply_failed(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        tx_bytes: Vec<u8>,
    ) -> Result<(), WalletError> {
        use moonproof_ledger::signatures::Signature;
        use moonproof_ledger::ledger::structure::{ProofMarker, Transaction};
        use moonproof_ledger::storage::db::InMemoryDB;
        use moonproof_ledger::transient_crypto::commitment::PureGeneratorPedersen;
        let tx: Transaction<Signature, ProofMarker, PureGeneratorPedersen, InMemoryDB> =
            moonproof_ledger::serialize::tagged_deserialize(&mut tx_bytes.as_slice()).map_err(|e| {
                WalletError::Serialization {
                    details: format!("DustState.apply_failed: deserialize tx: {e}"),
                }
            })?;
        self.mutate(|s| s.apply_failed(&tx));
        Ok(())
    }

    /// Alias for [`Self::apply_failed`] — matches the TS reference's
    /// `CoreWallet.revertTransaction`.
    pub fn revert_transaction(&self, tx_bytes: Vec<u8>) -> Result<(), WalletError> {
        self.apply_failed(tx_bytes)
    }
}

/// Re-hydrate a [`DustState`] from externally-persisted parts. The
/// inverse of "snapshot every accessor"; useful for hosts that load
/// state from disk after a restart. `local_bytes` is the
/// tagged-serialized `DustLocalState<InMemoryDB>`; `pending_dust` is
/// a list of `(qualified_dust_output_bytes, dust_nullifier_bytes)`
/// pairs.
#[derive(Clone, uniffi::Record)]
pub struct PendingDustSpend {
    pub utxo_bytes: Vec<u8>,
    pub nullifier_bytes: Vec<u8>,
}

#[uniffi::export]
#[allow(clippy::too_many_arguments)] // FFI surface — the binding mirrors the wallet API shape
pub fn dust_state_restore(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    local_bytes: Vec<u8>,
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    public_key: Arc<DustPublicKey>,
    pending_dust: Vec<PendingDustSpend>,
    applied_index: u64,
    highest_relevant_wallet_index: u64,
    highest_index: u64,
    highest_relevant_index: u64,
    is_connected: bool,
    network_id: NetworkId,
) -> Result<Arc<DustState>, WalletError> {
    use moonproof_ledger::ledger::dust::{DustLocalState, DustNullifier, QualifiedDustOutput};
    use moonproof_ledger::storage::db::InMemoryDB;
    use moonproof_wallet::dust::PendingDustSpend as RustPendingDustSpend;
    use moonproof_wallet::SyncProgress as RustSyncProgress;

    let local: DustLocalState<InMemoryDB> =
        moonproof_ledger::serialize::tagged_deserialize(&mut local_bytes.as_slice()).map_err(|e| {
            WalletError::Serialization {
                details: format!("dust_state_restore: deserialize local: {e}"),
            }
        })?;

    let mut pending = Vec::with_capacity(pending_dust.len());
    for p in pending_dust {
        let utxo: QualifiedDustOutput =
            moonproof_ledger::serialize::tagged_deserialize(&mut p.utxo_bytes.as_slice()).map_err(|e| {
                WalletError::Serialization {
                    details: format!("dust_state_restore: deserialize utxo: {e}"),
                }
            })?;
        let nullifier: DustNullifier = moonproof_ledger::serialize::tagged_deserialize(
            &mut p.nullifier_bytes.as_slice(),
        )
        .map_err(|e| WalletError::Serialization {
            details: format!("dust_state_restore: deserialize nullifier: {e}"),
        })?;
        pending.push(RustPendingDustSpend::new(utxo, nullifier));
    }

    let progress = RustSyncProgress {
        applied_index,
        highest_relevant_wallet_index,
        highest_index,
        highest_relevant_index,
        is_connected,
    };

    let inner = RustDustState::restore(
        local,
        public_key.inner,
        pending,
        progress,
        moonproof_wallet::ProtocolVersion::MIN_SUPPORTED,
        network_id.into(),
    );
    Ok(Arc::new(DustState {
        inner: Mutex::new(inner),
    }))
}

/// Dust wallet balance projected at `time_secs` (seconds since the
/// UNIX epoch). Available coins only — pending spends are excluded.
#[uniffi::export]
pub fn dust_wallet_balance(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    state: Arc<DustState>,
    time_secs: i64,
) -> Result<String, WalletError> {
    let snap = state.snapshot();
    let secs = u64::try_from(time_secs).map_err(|_| WalletError::InvalidAmount {
        details: format!("dust_wallet_balance: time_secs must be non-negative, got {time_secs}"),
    })?;
    let bal = rust_wallet_balance(&snap, Timestamp::from_secs(secs));
    Ok(bal.to_string())
}
