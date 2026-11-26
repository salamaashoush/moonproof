//! Network identity + endpoints surface for `UniFFI` hosts (Swift,
//! Kotlin, Python, Ruby, C#, Go).
//!
//! Mirrors `moonproof_wallet::session::{NetworkConfig, presets}` —
//! single source of truth shared with the CLI, the Flutter SDK, and
//! the napi bindings. Custom networks are first-class; construct a
//! [`NetworkConfig`] with any URLs + a `NetworkId::Custom { label }`
//! and the wallet treats it uniformly with the canonical presets.
//!
//! `UniFFI` doesn't render `Option<String>` distinct from `String?` so
//! all optional fields use the standard `Option<String>` shape on the
//! Rust side; bindings translate to the host's idiomatic optional.
//!
//! Side note: the Rust side records `presets` constants too — ensure
//! every URL change lives in `crates/wallet/src/session/presets.rs`,
//! not duplicated here.

use moonproof_wallet::session::{self as wallet_session, NetworkConfig as RustNetworkConfig};

use super::abstractions::NetworkId;

/// Resolved Midnight network endpoints + identity. Built-in presets
/// come from [`list_network_presets`] / [`network_preset`]; consumers
/// are free to construct their own with arbitrary URLs and a custom
/// `network_id`.
#[derive(Debug, Clone, uniffi::Record)]
pub struct NetworkConfig {
    pub name: String,
    pub indexer_http: String,
    pub node_ws: String,
    pub proof_server_url: Option<String>,
    pub proof_server_remote_url: Option<String>,
    pub network_id: NetworkId,
    pub chain_kind: String,
}

impl From<RustNetworkConfig> for NetworkConfig {
    fn from(c: RustNetworkConfig) -> Self {
        Self {
            name: c.name,
            indexer_http: c.indexer_http,
            node_ws: c.node_ws,
            proof_server_url: c.proof_server_url,
            proof_server_remote_url: c.proof_server_remote_url,
            network_id: c.network_id.into(),
            chain_kind: c.chain_kind,
        }
    }
}

impl From<NetworkConfig> for RustNetworkConfig {
    fn from(c: NetworkConfig) -> Self {
        Self {
            name: c.name,
            indexer_http: c.indexer_http,
            node_ws: c.node_ws,
            proof_server_url: c.proof_server_url,
            proof_server_remote_url: c.proof_server_remote_url,
            network_id: c.network_id.into(),
            chain_kind: c.chain_kind,
        }
    }
}

/// Every built-in Midnight network preset, in the order surfaced to
/// UIs. URLs come from `moonproof_wallet::session::presets` —
/// touching a network endpoint requires editing exactly one file.
#[uniffi::export]
#[must_use]
pub fn list_network_presets() -> Vec<NetworkConfig> {
    wallet_session::all_presets()
        .into_iter()
        .map(Into::into)
        .collect()
}

/// Look up a single preset by name. Accepts canonical `NetworkId`
/// strings plus the alias `"localdev"` → `"undeployed"`. Returns
/// `None` for unknown names.
#[uniffi::export]
#[must_use]
pub fn network_preset(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    name: String,
) -> Option<NetworkConfig> {
    wallet_session::preset_by_name(&name).map(Into::into)
}

/// Faucet URL for `network_name`, when one is published. Mainnet,
/// preprod, and localdev have no faucet.
#[uniffi::export]
#[must_use]
pub fn network_faucet_url(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "UniFFI passes exported arguments by value"
    )]
    network_name: String,
) -> Option<String> {
    wallet_session::faucet_url(&network_name)
}

/// `true` iff `network` is the production main-net (real funds).
/// Hosts surface their own confirmation prompts for mainnet
/// operations; the wallet SDK no longer refuses them.
#[uniffi::export]
pub fn network_is_mainnet(network: NetworkConfig) -> bool {
    let rust: RustNetworkConfig = network.into();
    rust.is_mainnet()
}

/// `true` iff `network` carries real-fund-class state — mainnet or the
/// preprod staging promotion environment. Used by hosts to default to
/// `Finalized` submission and to surface extra warnings.
#[uniffi::export]
pub fn network_is_fund_class(network: NetworkConfig) -> bool {
    let rust: RustNetworkConfig = network.into();
    rust.is_fund_class()
}
