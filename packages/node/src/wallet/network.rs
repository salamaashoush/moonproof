//! Network identity + endpoints surface for the JS binding.
//!
//! Mirrors `moonproof_wallet::session::{NetworkConfig, presets}` so a
//! JS consumer gets the same canonical preset table the CLI ships
//! and the Flutter SDK ships. Custom networks are first-class —
//! construct a [`NetworkConfig`] with any URLs + `network_id_label`
//! (e.g. `"custom-stage"`) and it round-trips through every API in
//! this crate.

use moonproof_macros::js_export;
use moonproof_wallet::session::{self as wallet_session, NetworkConfig as RustNetworkConfig};

use crate::wallet::abstractions::NetworkId;

/// Resolved Midnight network endpoints + identity. Built-in presets
/// are produced by [`list_network_presets`] / [`network_preset`];
/// callers free to construct their own with any URLs + a
/// `network_id` label (use [`crate::wallet::abstractions::network_id_custom`]
/// for non-canonical labels).
#[js_export(object)]
#[derive(Clone)]
pub struct NetworkConfig {
    /// Human-readable handle (`"localdev"`, `"testnet"`, … or
    /// anything for a custom network).
    pub name: String,
    /// Indexer GraphQL HTTP endpoint, e.g.
    /// `https://indexer.preview.midnight.network/api/v4/graphql`.
    pub indexer_http: String,
    /// Substrate node WebSocket endpoint, e.g.
    /// `wss://rpc.preview.midnight.network`.
    pub node_ws: String,
    /// Default LOCAL proof-server URL (typically
    /// `http://127.0.0.1:6300` for the dev-loop harness).
    pub proof_server_url: Option<String>,
    /// Official REMOTE proof-server URL hosted by the network
    /// operator; `None` for `localdev`.
    pub proof_server_remote_url: Option<String>,
    /// `NetworkId` the wallet stamps onto outgoing transactions.
    pub network_id: NetworkId,
    /// Canonical chain family label (`"mainnet"`, `"preprod"`,
    /// `"testnet"`, `"localdev"`, …). Drives the
    /// `assert_not_mainnet` guard.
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
/// UIs (least → most production: localdev, devnet, qanet, preview,
/// testnet, preprod, mainnet). URLs come from
/// `moonproof_wallet::session::presets` — single source of truth
/// across CLI / SDK / napi / wasm / uniffi.
#[js_export]
#[must_use]
pub fn list_network_presets() -> Vec<NetworkConfig> {
    wallet_session::all_presets()
        .into_iter()
        .map(Into::into)
        .collect()
}

/// Look up a single preset by name. Accepts canonical `NetworkId`
/// strings plus the alias `"localdev"` → `"undeployed"`. Returns
/// `null` for unknown names — caller falls back to a custom
/// `NetworkConfig`.
#[js_export]
#[must_use]
pub fn network_preset(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    name: String,
) -> Option<NetworkConfig> {
    wallet_session::preset_by_name(&name).map(Into::into)
}

/// Public faucet URL for `network_name`, when one is published.
/// Mainnet, preprod, and localdev have no faucet.
#[js_export]
#[must_use]
pub fn network_faucet_url(
    #[expect(
        clippy::needless_pass_by_value,
        reason = "napi passes exported arguments by value"
    )]
    network_name: String,
) -> Option<String> {
    wallet_session::faucet_url(&network_name)
}

/// `true` iff `network` is production mainnet (real funds). JS hosts
/// surface their own confirmation prompts; the wallet SDK no longer
/// refuses mainnet calls.
#[js_export]
#[must_use]
pub fn network_is_mainnet(network: NetworkConfig) -> bool {
    let rust: RustNetworkConfig = network.into();
    rust.is_mainnet()
}

/// `true` iff `network` carries real-fund-class state — mainnet or
/// preprod. Hosts default to `Finalized` submission and warning UX
/// for these.
#[js_export]
#[must_use]
pub fn network_is_fund_class(network: NetworkConfig) -> bool {
    let rust: RustNetworkConfig = network.into();
    rust.is_fund_class()
}
