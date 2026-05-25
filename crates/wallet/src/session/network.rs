//! Resolved network endpoints + chain identity.
//!
//! `NetworkConfig` is the canonical "endpoints + chain kind" bundle the
//! session pipeline needs to open node + indexer clients and stamp
//! transactions with the correct `NetworkId`. Hosts (CLI, Flutter SDK,
//! integration tests) populate the struct from whatever config layer
//! they have — the session module itself doesn't know about TOML files
//! or platform-specific config search paths.

use crate::abstractions::NetworkId;

/// Resolved network endpoints + chain identity. Built by callers from
/// their host-specific config layer; consumers use it to open node +
/// indexer clients and to stamp transactions with the right
/// `NetworkId`.
#[derive(Debug, Clone)]
pub struct NetworkConfig {
    pub name: String,
    pub indexer_http: String,
    pub node_ws: String,
    /// Default LOCAL proof-server URL for the network — typically
    /// `http://127.0.0.1:6300` (the dev-loop harness server). Used
    /// when the user picks `LocalProofServer` as their proving
    /// backend without overriding the URL.
    pub proof_server_url: Option<String>,
    /// Official REMOTE proof-server URL hosted by the network
    /// operator. `None` for `localdev` (no public remote). Used
    /// when the user picks `RemoteOfficial` as their proving
    /// backend.
    pub proof_server_remote_url: Option<String>,
    pub network_id: NetworkId,
    pub chain_kind: String,
}

impl NetworkConfig {
    /// `true` iff this network is the production main-net (real funds).
    ///
    /// Returns `false` for `preprod` — preprod is the staging promotion
    /// environment but matches the upstream wallet's policy of treating
    /// it as just another network identifier (see
    /// `midnight-wallet/packages/abstractions/src/NetworkId.ts`). The
    /// CLI layer surfaces an extra confirmation prompt for mainnet only.
    #[must_use]
    pub fn is_mainnet(&self) -> bool {
        self.chain_kind.as_str() == "mainnet"
    }

    /// `true` iff this network carries real-fund-class state — mainnet
    /// or preprod (the official staging promotion environment). Hosts
    /// use this to default to `Finalized` submission and to gate any
    /// non-reversible automation with extra confirmation.
    #[must_use]
    pub fn is_fund_class(&self) -> bool {
        matches!(self.chain_kind.as_str(), "mainnet" | "preprod")
    }
}

/// Map a `chain_kind` (the canonical chain family label) to the
/// [`NetworkId`] the wallet facade encodes into transactions.
#[must_use]
pub fn network_id_for_chain_kind(chain_kind: &str, fallback: &str) -> NetworkId {
    match chain_kind {
        "mainnet" => NetworkId::MainNet,
        "testnet" => NetworkId::TestNet,
        "devnet" => NetworkId::DevNet,
        "qanet" => NetworkId::QaNet,
        "preview" => NetworkId::Preview,
        "preprod" => NetworkId::PreProd,
        "localdev" | "undeployed" => NetworkId::Undeployed,
        other => NetworkId::from_label(other.is_empty().then_some(fallback).unwrap_or(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_id_mapping_covers_known_chain_kinds() {
        assert!(matches!(
            network_id_for_chain_kind("mainnet", "n"),
            NetworkId::MainNet
        ));
        assert!(matches!(
            network_id_for_chain_kind("testnet", "n"),
            NetworkId::TestNet
        ));
        assert!(matches!(
            network_id_for_chain_kind("localdev", "n"),
            NetworkId::Undeployed
        ));
        assert!(matches!(
            network_id_for_chain_kind("undeployed", "n"),
            NetworkId::Undeployed
        ));
        match network_id_for_chain_kind("acme-stage", "n") {
            NetworkId::Custom(s) => assert_eq!(s, "acme-stage"),
            other => panic!("expected Custom, got {other:?}"),
        }
    }

    #[test]
    fn is_mainnet_flags_only_mainnet() {
        let mn = NetworkConfig {
            name: "n".to_owned(),
            indexer_http: String::new(),
            node_ws: String::new(),
            proof_server_url: None,
            proof_server_remote_url: None,
            network_id: NetworkId::MainNet,
            chain_kind: "mainnet".to_owned(),
        };
        assert!(mn.is_mainnet());
        // preprod is the staging promotion environment but the wallet
        // SDK treats it as just another network — only `mainnet` carries
        // the strict CLI-side confirmation.
        let pp = NetworkConfig {
            chain_kind: "preprod".to_owned(),
            ..mn.clone()
        };
        assert!(!pp.is_mainnet());
        assert!(pp.is_fund_class());
        let local = NetworkConfig {
            chain_kind: "localdev".to_owned(),
            ..mn
        };
        assert!(!local.is_mainnet());
        assert!(!local.is_fund_class());
    }


    #[test]
    fn network_config_roundtrips_proof_server_url() {
        let cfg = NetworkConfig {
            name: "n".to_owned(),
            indexer_http: String::new(),
            node_ws: String::new(),
            proof_server_url: Some("http://127.0.0.1:6300".to_owned()),
            proof_server_remote_url: None,
            network_id: NetworkId::Undeployed,
            chain_kind: "localdev".to_owned(),
        };
        assert_eq!(
            cfg.proof_server_url.as_deref(),
            Some("http://127.0.0.1:6300")
        );
    }
}
