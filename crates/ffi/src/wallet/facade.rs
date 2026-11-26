//! Wallet facade — `FacadeState` Object plus the aggregate
//! [`FacadeSyncProgress`] view across the three sub-wallets.
//!
//! `FacadeState` composes the three sub-wallets (shielded /
//! unshielded / dust). Constructing it takes existing
//! [`crate::wallet::shielded::ShieldedState`],
//! [`crate::wallet::unshielded::UnshieldedState`], and
//! [`crate::wallet::dust::DustState`] handles plus the network id;
//! after construction the facade owns the sub-wallets internally.

use std::sync::{Arc, Mutex};

use moonproof_wallet::facade::{
    FacadeState as RustFacadeState, FacadeSyncProgress as RustFacadeSyncProgress,
};
use moonproof_wallet::{NetworkId as RustNetworkId, ProtocolVersion as RustProtocolVersion};

use crate::wallet::abstractions::{NetworkId, ProtocolVersion, SyncProgress};
use crate::wallet::dust::DustState;
use crate::wallet::shielded::ShieldedState;
use crate::wallet::unshielded::UnshieldedState;

/// Aggregate view across the three sub-wallets.
#[derive(Clone, uniffi::Record)]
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

/// Aggregate connectivity — true iff every sub-wallet is connected.
#[uniffi::export]
#[must_use]
pub fn facade_progress_is_connected(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    progress: FacadeSyncProgress,
) -> bool {
    use moonproof_wallet::SyncProgress as RustSyncProgress;
    let p = RustFacadeSyncProgress {
        shielded: RustSyncProgress::from(progress.shielded),
        unshielded: RustSyncProgress::from(progress.unshielded),
        dust: RustSyncProgress::from(progress.dust),
    };
    p.is_connected()
}

#[uniffi::export]
#[must_use]
pub fn facade_progress_is_strictly_complete(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    progress: FacadeSyncProgress,
) -> bool {
    use moonproof_wallet::SyncProgress as RustSyncProgress;
    let p = RustFacadeSyncProgress {
        shielded: RustSyncProgress::from(progress.shielded),
        unshielded: RustSyncProgress::from(progress.unshielded),
        dust: RustSyncProgress::from(progress.dust),
    };
    p.is_strictly_complete()
}

#[uniffi::export]
#[must_use]
pub fn facade_progress_is_complete_within(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    progress: FacadeSyncProgress,
    max_gap: u64,
) -> bool {
    use moonproof_wallet::SyncProgress as RustSyncProgress;
    let p = RustFacadeSyncProgress {
        shielded: RustSyncProgress::from(progress.shielded),
        unshielded: RustSyncProgress::from(progress.unshielded),
        dust: RustSyncProgress::from(progress.dust),
    };
    p.is_complete_within(max_gap)
}

#[uniffi::export]
#[must_use]
pub fn facade_progress_min_applied_index(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    progress: FacadeSyncProgress,
) -> u64 {
    use moonproof_wallet::SyncProgress as RustSyncProgress;
    let p = RustFacadeSyncProgress {
        shielded: RustSyncProgress::from(progress.shielded),
        unshielded: RustSyncProgress::from(progress.unshielded),
        dust: RustSyncProgress::from(progress.dust),
    };
    p.min_applied_index()
}

#[uniffi::export]
#[must_use]
pub fn facade_progress_max_highest_index(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    progress: FacadeSyncProgress,
) -> u64 {
    use moonproof_wallet::SyncProgress as RustSyncProgress;
    let p = RustFacadeSyncProgress {
        shielded: RustSyncProgress::from(progress.shielded),
        unshielded: RustSyncProgress::from(progress.unshielded),
        dust: RustSyncProgress::from(progress.dust),
    };
    p.max_highest_index()
}

/// Combined state bundle. Methods take `&self` and mutate the inner
/// state behind a `Mutex` (mirrors the sub-wallet handles).
#[derive(uniffi::Object)]
pub struct FacadeState {
    inner: Mutex<RustFacadeState>,
}

impl FacadeState {
    fn read<R, F>(&self, f: F) -> R
    where
        F: FnOnce(&RustFacadeState) -> R,
    {
        let g = self.inner.lock().expect("FacadeState mutex poisoned");
        f(&g)
    }

    fn mutate<F>(&self, f: F)
    where
        F: FnOnce(RustFacadeState) -> RustFacadeState,
    {
        let mut g = self.inner.lock().expect("FacadeState mutex poisoned");
        let next = f(g.clone());
        *g = next;
    }

    /// Sibling-module helper: snapshot + transform + commit.
    ///
    /// Hands the closure a clone of the inner state. If it returns
    /// `Ok((result, next_state))`, the inner state is replaced and
    /// `result` is forwarded; if it returns `Err`, the inner state is
    /// left untouched and the error propagates.
    pub(crate) fn transform_with<R, F>(&self, f: F) -> Result<R, crate::error::WalletError>
    where
        F: FnOnce(RustFacadeState) -> Result<(R, RustFacadeState), crate::error::WalletError>,
    {
        let mut g = self.inner.lock().expect("FacadeState mutex poisoned");
        let (result, next) = f(g.clone())?;
        *g = next;
        Ok(result)
    }
}

#[uniffi::export]
impl FacadeState {
    /// Construct from existing sub-wallet handles. The sub-wallet
    /// states' current snapshots are copied into the facade — further
    /// mutations to the original handles will not be reflected here.
    #[uniffi::constructor]
    pub fn new(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        shielded: Arc<ShieldedState>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        unshielded: Arc<UnshieldedState>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        dust: Arc<DustState>,
        network_id: NetworkId,
    ) -> Arc<Self> {
        let st = RustFacadeState::new(
            shielded.snapshot(),
            unshielded.snapshot(),
            dust.snapshot(),
            RustNetworkId::from(network_id),
        );
        Arc::new(Self {
            inner: Mutex::new(st),
        })
    }

    pub fn network_id(&self) -> NetworkId {
        self.read(|s| s.network_id().clone().into())
    }

    pub fn protocol_version(&self) -> ProtocolVersion {
        self.read(|s| s.protocol_version().into())
    }

    pub fn unshielded_progress(&self) -> SyncProgress {
        self.read(|s| s.unshielded_progress().into())
    }

    pub fn progress(&self) -> FacadeSyncProgress {
        self.read(|s| s.progress().into())
    }

    pub fn is_synced(&self) -> bool {
        self.read(moonproof_wallet::FacadeState::is_synced)
    }

    pub fn set_protocol_version(&self, v: ProtocolVersion) {
        self.mutate(|s| s.with_protocol_version(RustProtocolVersion::from(v)));
    }

    pub fn set_unshielded_progress(&self, progress: SyncProgress) {
        self.mutate(|s| s.with_unshielded_progress(progress.into()));
    }

    /// Release the coins, `UTxOs` and Dust a transaction booked, after the
    /// chain rejected it or it was abandoned before submission. Takes
    /// the tagged bytes of an unproven, proven or finalized transaction.
    pub fn revert_transaction(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        transaction_bytes: Vec<u8>,
    ) -> Result<(), crate::error::WalletError> {
        self.transform_with(|s| Ok(((), s.revert_serialized_transaction(&transaction_bytes)?)))
    }

    /// Release what a transaction booked in the fallible segments the
    /// chain did not apply, after it was included as a partial success.
    /// The guaranteed segment and the segments that succeeded spent
    /// their coins on chain, so nothing of theirs is released. Takes the
    /// tagged bytes of an unproven, proven or finalized transaction.
    pub fn revert_failed_segments(
        &self,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        transaction_bytes: Vec<u8>,
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        failed_segments: Vec<u16>,
    ) -> Result<(), crate::error::WalletError> {
        self.transform_with(|s| {
            Ok((
                (),
                s.revert_serialized_failed_segments(&transaction_bytes, &failed_segments)?,
            ))
        })
    }
}
