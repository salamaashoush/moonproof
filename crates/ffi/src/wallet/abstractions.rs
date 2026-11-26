//! Wallet abstractions — `NetworkId`, `ProtocolVersion`,
//! `SyncProgress`, `WalletSeed`. Mirrors of the Rust types in
//! `moonproof_wallet::abstractions` with conversions in both directions.

use std::sync::Arc;

use moonproof_wallet::{
    NetworkId as RustNetworkId, ProtocolVersion as RustProtocolVersion,
    ProtocolVersionRange as RustProtocolVersionRange, SyncProgress as RustSyncProgress,
    WalletSeed as RustWalletSeed,
};

use crate::error::WalletError;

/// Named Midnight networks plus a `Custom` escape hatch carrying its
/// label. Mirror of `moonproof_wallet::NetworkId`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum NetworkId {
    MainNet,
    TestNet,
    DevNet,
    QaNet,
    Undeployed,
    Preview,
    PreProd,
    Custom { label: String },
}

impl From<RustNetworkId> for NetworkId {
    fn from(n: RustNetworkId) -> Self {
        match n {
            RustNetworkId::MainNet => Self::MainNet,
            RustNetworkId::TestNet => Self::TestNet,
            RustNetworkId::DevNet => Self::DevNet,
            RustNetworkId::QaNet => Self::QaNet,
            RustNetworkId::Undeployed => Self::Undeployed,
            RustNetworkId::Preview => Self::Preview,
            RustNetworkId::PreProd => Self::PreProd,
            RustNetworkId::Custom(label) => Self::Custom { label },
        }
    }
}

impl From<NetworkId> for RustNetworkId {
    fn from(n: NetworkId) -> Self {
        match n {
            NetworkId::MainNet => Self::MainNet,
            NetworkId::TestNet => Self::TestNet,
            NetworkId::DevNet => Self::DevNet,
            NetworkId::QaNet => Self::QaNet,
            NetworkId::Undeployed => Self::Undeployed,
            NetworkId::Preview => Self::Preview,
            NetworkId::PreProd => Self::PreProd,
            NetworkId::Custom { label } => Self::Custom(label),
        }
    }
}

/// Stable label string for any `NetworkId`. For `Custom`, returns the
/// label that was passed in. For named networks, returns
/// `mainnet`/`testnet`/etc.
#[uniffi::export]
#[must_use]
pub fn network_id_label(id: NetworkId) -> String {
    RustNetworkId::from(id).as_str().to_owned()
}

/// Parse a label into a `NetworkId`. Unknown labels round-trip through
/// `NetworkId::Custom`.
#[uniffi::export]
#[must_use]
pub fn network_id_from_label(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    label: String,
) -> NetworkId {
    RustNetworkId::from_label(&label).into()
}

/// Midnight protocol version. Mirrors
/// `moonproof_wallet::ProtocolVersion`.
#[derive(Debug, Clone, Copy, uniffi::Record)]
pub struct ProtocolVersion {
    pub raw: u64,
}

impl From<RustProtocolVersion> for ProtocolVersion {
    fn from(v: RustProtocolVersion) -> Self {
        Self { raw: v.0 }
    }
}

impl From<ProtocolVersion> for RustProtocolVersion {
    fn from(v: ProtocolVersion) -> Self {
        Self(v.raw)
    }
}

/// Half-open protocol version range.
#[derive(Debug, Clone, Copy, uniffi::Record)]
pub struct ProtocolVersionRange {
    pub start: ProtocolVersion,
    pub end: ProtocolVersion,
}

impl From<RustProtocolVersionRange> for ProtocolVersionRange {
    fn from(r: RustProtocolVersionRange) -> Self {
        Self {
            start: r.start.into(),
            end: r.end.into(),
        }
    }
}

/// Progress snapshot of a wallet's chain-sync loop.
#[derive(Debug, Clone, Copy, uniffi::Record)]
pub struct SyncProgress {
    pub applied_index: u64,
    pub highest_relevant_wallet_index: u64,
    pub highest_index: u64,
    pub highest_relevant_index: u64,
    pub is_connected: bool,
}

impl From<RustSyncProgress> for SyncProgress {
    fn from(p: RustSyncProgress) -> Self {
        Self {
            applied_index: p.applied_index,
            highest_relevant_wallet_index: p.highest_relevant_wallet_index,
            highest_index: p.highest_index,
            highest_relevant_index: p.highest_relevant_index,
            is_connected: p.is_connected,
        }
    }
}

impl From<SyncProgress> for RustSyncProgress {
    fn from(p: SyncProgress) -> Self {
        Self {
            applied_index: p.applied_index,
            highest_relevant_wallet_index: p.highest_relevant_wallet_index,
            highest_index: p.highest_index,
            highest_relevant_index: p.highest_relevant_index,
            is_connected: p.is_connected,
        }
    }
}

/// Default max-gap (50) used by `sync_progress_is_complete`.
#[uniffi::export]
#[must_use]
pub fn sync_progress_default_max_gap() -> u64 {
    RustSyncProgress::DEFAULT_MAX_GAP
}

/// Sync is complete within `max_gap` of the highest relevant index AND
/// the connection is live.
#[uniffi::export]
#[must_use]
pub fn sync_progress_is_complete_within(progress: SyncProgress, max_gap: u64) -> bool {
    RustSyncProgress::from(progress).is_complete_within(max_gap)
}

/// Applied index has reached the highest relevant index exactly.
#[uniffi::export]
#[must_use]
pub fn sync_progress_is_strictly_complete(progress: SyncProgress) -> bool {
    RustSyncProgress::from(progress).is_strictly_complete()
}

/// Convenience: complete within the default gap.
#[uniffi::export]
#[must_use]
pub fn sync_progress_is_complete(progress: SyncProgress) -> bool {
    RustSyncProgress::from(progress).is_complete()
}

/// Opaque BIP32-compatible seed. Bytes zeroize on drop.
#[derive(uniffi::Object)]
pub struct WalletSeed {
    inner: RustWalletSeed,
}

#[uniffi::export]
impl WalletSeed {
    /// Construct from raw seed bytes. BIP32 enforces 16..=64 byte length
    /// at derivation time, not here.
    #[uniffi::constructor]
    pub fn from_bytes(plaintext: Vec<u8>) -> Arc<Self> {
        Arc::new(Self {
            inner: RustWalletSeed::from_bytes(plaintext),
        })
    }

    /// Construct from a hex string. Returns `WalletError::InvalidSeed`
    /// on bad hex.
    #[uniffi::constructor]
    pub fn from_hex(
        #[expect(
            clippy::needless_pass_by_value,
            reason = "UniFFI passes exported arguments by value"
        )]
        hex_str: String,
    ) -> Result<Arc<Self>, WalletError> {
        Ok(Arc::new(Self {
            inner: RustWalletSeed::from_hex(&hex_str).map_err(|e| WalletError::InvalidSeed {
                details: e.to_string(),
            })?,
        }))
    }

    pub fn as_bytes(&self) -> Vec<u8> {
        self.inner.as_bytes().to_vec()
    }
}
