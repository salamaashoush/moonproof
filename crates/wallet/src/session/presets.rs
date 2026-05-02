//! Built-in [`NetworkConfig`] presets for the named Midnight networks.
//!
//! Single source of truth for network endpoints across moonproof —
//! CLI's `[networks.*]` defaults, the Flutter SDK's `list_network_presets`
//! bridge fn, and any future host (UniFFI etc.) all read from here.
//!
//! URL templates verified against:
//! - `midnight-js/testkit-js/src/test-environment/test-environments/*` (preview, preprod, qanet),
//! - `midnight-wallet/packages/e2e-tests/src/tests/test-fixture.ts` (testnet, devnet, qanet),
//! - `example-bboard/bboard-cli/src/config.ts` (preview, preprod).
//!
//! Quirks captured here (don't generate from `name` alone):
//! - `testnet`'s host is `testnet-02.midnight.network`, not `testnet.…`.
//! - `qanet`'s host is `qanet.dev.midnight.network` (extra `.dev.`).
//! - `mainnet`'s URLs are extrapolated from the pattern; the network
//!   isn't deployed in any open repo file we can verify against.
//! - The proof-server URL is never public; always defaults to
//!   `http://127.0.0.1:6300` and is overridable per-host.

use crate::abstractions::NetworkId;

use super::network::NetworkConfig;

/// Default proof-server URL — local in-process is the production
/// expectation; remote proof servers are an opt-in override.
pub const DEFAULT_LOCAL_PROOF_SERVER: &str = "http://127.0.0.1:6300";

/// Names of every built-in preset, in the order surfaced to the UI
/// (least → most production). Use [`preset_by_name`] to look up.
///
/// Scope is intentionally narrow: only the three networks moonproof
/// targets day-to-day. testnet / devnet / qanet / mainnet aren't on
/// the supported matrix — power users wanting them edit
/// `[networks.NAME]` in `moonproof.toml` (CLI) or "Add custom
/// network" in Settings (Flutter wallet).
pub const PRESET_NAMES: &[&str] = &["localdev", "localdev-emulator", "preview", "preprod"];

/// Look up a preset by name. Names match `NetworkId` strings except
/// for `localdev` (which carries `NetworkId::Undeployed`).
#[must_use]
pub fn preset_by_name(name: &str) -> Option<NetworkConfig> {
    Some(match name {
        "localdev" | "undeployed" => localdev(),
        "localdev-emulator" => localdev_android_emulator(),
        "preview" => preview(),
        "preprod" => preprod(),
        _ => return None,
    })
}

/// All built-in presets, in the order returned by [`PRESET_NAMES`].
#[must_use]
pub fn all_presets() -> Vec<NetworkConfig> {
    PRESET_NAMES
        .iter()
        .filter_map(|n| preset_by_name(n))
        .collect()
}

/// Local-dev harness — `moonproof dev start` brings up a node +
/// indexer + proof-server at these ports.
#[must_use]
pub fn localdev() -> NetworkConfig {
    NetworkConfig {
        name: "localdev".to_owned(),
        indexer_http: "http://127.0.0.1:8088/api/v4/graphql".to_owned(),
        node_ws: "ws://127.0.0.1:9944".to_owned(),
        proof_server_url: Some(DEFAULT_LOCAL_PROOF_SERVER.to_owned()),
        proof_server_remote_url: None,
        network_id: NetworkId::Undeployed,
        chain_kind: "localdev".to_owned(),
    }
}

/// Local-dev harness reachable from inside the Android emulator.
/// The emulator's `127.0.0.1` is the emulator itself; the host's
/// loopback is `10.0.2.2`. Same ports as [`localdev`], same chain.
/// Pick this preset when running the wallet on an Android emulator
/// and the harness is up on the developer's host.
#[must_use]
pub fn localdev_android_emulator() -> NetworkConfig {
    NetworkConfig {
        name: "localdev-emulator".to_owned(),
        indexer_http: "http://10.0.2.2:8088/api/v4/graphql".to_owned(),
        node_ws: "ws://10.0.2.2:9944".to_owned(),
        proof_server_url: Some("http://10.0.2.2:6300".to_owned()),
        proof_server_remote_url: None,
        network_id: NetworkId::Undeployed,
        chain_kind: "localdev".to_owned(),
    }
}

#[must_use]
pub fn preview() -> NetworkConfig {
    NetworkConfig {
        name: "preview".to_owned(),
        indexer_http: "https://indexer.preview.midnight.network/api/v4/graphql".to_owned(),
        node_ws: "wss://rpc.preview.midnight.network".to_owned(),
        proof_server_url: Some(DEFAULT_LOCAL_PROOF_SERVER.to_owned()),
        proof_server_remote_url: Some("https://proof-server.preview.midnight.network".to_owned()),
        network_id: NetworkId::Preview,
        chain_kind: "preview".to_owned(),
    }
}

#[must_use]
pub fn preprod() -> NetworkConfig {
    NetworkConfig {
        name: "preprod".to_owned(),
        indexer_http: "https://indexer.preprod.midnight.network/api/v4/graphql".to_owned(),
        node_ws: "wss://rpc.preprod.midnight.network".to_owned(),
        proof_server_url: Some(DEFAULT_LOCAL_PROOF_SERVER.to_owned()),
        proof_server_remote_url: Some("https://proof-server.preprod.midnight.network".to_owned()),
        network_id: NetworkId::PreProd,
        chain_kind: "preprod".to_owned(),
    }
}

/// Faucet URL for `name`, when one is published. Only `preview` has
/// a public faucet on the supported preset matrix; preprod is the
/// staging promotion environment (real funds, no faucet) and
/// localdev runs against the local-dev harness genesis allocation.
#[must_use]
pub fn faucet_url(name: &str) -> Option<String> {
    let host = match name {
        "preview" => "faucet.preview.midnight.network",
        _ => return None,
    };
    Some(format!("https://{host}/api/request-tokens"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_name_resolves() {
        for name in PRESET_NAMES {
            assert!(preset_by_name(name).is_some(), "preset `{name}` missing");
        }
    }

    #[test]
    fn all_presets_returns_full_list() {
        assert_eq!(all_presets().len(), PRESET_NAMES.len());
    }

    #[test]
    fn localdev_resolves_via_undeployed_alias() {
        let lhs = preset_by_name("localdev").unwrap();
        let rhs = preset_by_name("undeployed").unwrap();
        assert_eq!(lhs.indexer_http, rhs.indexer_http);
        assert_eq!(lhs.node_ws, rhs.node_ws);
    }

    #[test]
    fn preprod_and_localdev_have_no_faucet() {
        assert!(faucet_url("preprod").is_none());
        assert!(faucet_url("localdev").is_none());
    }

    #[test]
    fn preview_has_faucet() {
        assert!(faucet_url("preview").is_some());
    }
}
