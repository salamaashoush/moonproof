//! Cross-cutting wallet primitives — `NetworkId`, `ProtocolVersion`,
//! `SyncProgress`.
//!
//! Mirrors `moonproof_wallet::abstractions`.

use moonproof_wallet::{
    NetworkId as RustNetworkId, ProtocolVersion as RustProtocolVersion,
    SyncProgress as RustSyncProgress,
};
use napi_derive::napi;

// ============================================================================
// NetworkId
// ============================================================================

/// Midnight network identifier. The wallet's `NetworkId` is an
/// open-ended enum (it has a `Custom(String)` variant for local
/// deployments), so we surface it as a string label here. Use
/// [`network_id_main_net`] / [`network_id_test_net`] /
/// [`network_id_dev_net`] / [`network_id_undeployed`] /
/// [`network_id_qa_net`] / [`network_id_preview`] /
/// [`network_id_pre_prod`] to construct the canonical built-ins;
/// any other string becomes a `Custom`.
#[napi(object)]
#[derive(Clone)]
pub struct NetworkId {
    pub label: String,
}

impl From<NetworkId> for RustNetworkId {
    fn from(v: NetworkId) -> Self {
        RustNetworkId::from(v.label)
    }
}

impl From<RustNetworkId> for NetworkId {
    fn from(v: RustNetworkId) -> Self {
        Self {
            label: v.as_str().to_string(),
        }
    }
}

/// Built-in `MainNet` identifier.
#[napi]
#[must_use]
pub fn network_id_main_net() -> NetworkId {
    RustNetworkId::MainNet.into()
}

/// Built-in `TestNet` identifier.
#[napi]
#[must_use]
pub fn network_id_test_net() -> NetworkId {
    RustNetworkId::TestNet.into()
}

/// Built-in `DevNet` identifier.
#[napi]
#[must_use]
pub fn network_id_dev_net() -> NetworkId {
    RustNetworkId::DevNet.into()
}

/// Built-in `Undeployed` identifier — the local-dev network.
#[napi]
#[must_use]
pub fn network_id_undeployed() -> NetworkId {
    RustNetworkId::Undeployed.into()
}

/// Built-in `QaNet` identifier.
#[napi]
#[must_use]
pub fn network_id_qa_net() -> NetworkId {
    RustNetworkId::QaNet.into()
}

/// Built-in `Preview` identifier.
#[napi]
#[must_use]
pub fn network_id_preview() -> NetworkId {
    RustNetworkId::Preview.into()
}

/// Built-in `PreProd` identifier.
#[napi]
#[must_use]
pub fn network_id_pre_prod() -> NetworkId {
    RustNetworkId::PreProd.into()
}

/// Build a custom (non-built-in) network identifier.
#[napi]
#[must_use]
pub fn network_id_custom(label: String) -> NetworkId {
    RustNetworkId::Custom(label).into()
}

// ============================================================================
// ProtocolVersion
// ============================================================================

/// Numeric protocol version. The chain's runtime version that produced
/// the data the wallet is currently synced against.
#[napi(object)]
#[derive(Clone)]
pub struct ProtocolVersion {
    /// Decimal-string `u64` — JS `BigInt` consumers can `BigInt(s)` it.
    /// We surface as string here so the entire wallet API is uniform
    /// in its number marshaling (`u64` / `u128` / `i256` all ride as
    /// decimal strings).
    pub value: String,
}

impl From<RustProtocolVersion> for ProtocolVersion {
    fn from(v: RustProtocolVersion) -> Self {
        Self {
            value: v.0.to_string(),
        }
    }
}

impl TryFrom<ProtocolVersion> for RustProtocolVersion {
    type Error = napi::Error;
    fn try_from(v: ProtocolVersion) -> napi::Result<Self> {
        let n = v
            .value
            .parse::<u64>()
            .map_err(|e| napi::Error::from_reason(format!("ProtocolVersion.value: {e}")))?;
        Ok(RustProtocolVersion(n))
    }
}

/// Minimum protocol version this build accepts.
#[napi]
#[must_use]
pub fn protocol_version_min_supported() -> ProtocolVersion {
    RustProtocolVersion::MIN_SUPPORTED.into()
}

/// Maximum protocol version this build accepts.
#[napi]
#[must_use]
pub fn protocol_version_max_supported() -> ProtocolVersion {
    RustProtocolVersion::MAX_SUPPORTED.into()
}

// ============================================================================
// SyncProgress
// ============================================================================

/// Sync progress tracker shared across every sub-wallet.
///
/// `applied_index`: highest tx id this wallet has applied locally.
/// `highest_relevant_wallet_index`: highest tx id that touched our keys.
/// `highest_index`: chain tip.
/// `highest_relevant_index`: chain-tip-equivalent for relevant txs.
/// `is_connected`: whether the most recent indexer poll succeeded.
#[napi(object)]
#[derive(Clone)]
pub struct SyncProgress {
    pub applied_index: String,
    pub highest_relevant_wallet_index: String,
    pub highest_index: String,
    pub highest_relevant_index: String,
    pub is_connected: bool,
}

impl From<RustSyncProgress> for SyncProgress {
    fn from(v: RustSyncProgress) -> Self {
        Self {
            applied_index: v.applied_index.to_string(),
            highest_relevant_wallet_index: v.highest_relevant_wallet_index.to_string(),
            highest_index: v.highest_index.to_string(),
            highest_relevant_index: v.highest_relevant_index.to_string(),
            is_connected: v.is_connected,
        }
    }
}

impl TryFrom<SyncProgress> for RustSyncProgress {
    type Error = napi::Error;
    fn try_from(v: SyncProgress) -> napi::Result<Self> {
        Ok(Self {
            applied_index: v.applied_index.parse().map_err(|e| {
                napi::Error::from_reason(format!("SyncProgress.applied_index: {e}"))
            })?,
            highest_relevant_wallet_index: v.highest_relevant_wallet_index.parse().map_err(
                |e| {
                    napi::Error::from_reason(format!(
                        "SyncProgress.highest_relevant_wallet_index: {e}"
                    ))
                },
            )?,
            highest_index: v.highest_index.parse().map_err(|e| {
                napi::Error::from_reason(format!("SyncProgress.highest_index: {e}"))
            })?,
            highest_relevant_index: v.highest_relevant_index.parse().map_err(|e| {
                napi::Error::from_reason(format!("SyncProgress.highest_relevant_index: {e}"))
            })?,
            is_connected: v.is_connected,
        })
    }
}

/// Default sync progress — every numeric field is 0,
/// `is_connected = false`.
#[napi]
#[must_use]
pub fn sync_progress_default() -> SyncProgress {
    RustSyncProgress::default().into()
}
