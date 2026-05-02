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
    /// `true` iff this network is one moonproof refuses to issue
    /// fund-loss-class operations against. Layered defense above the
    /// runtime chain-id sniff in [`assert_not_mainnet`].
    #[must_use]
    pub fn is_mainnet(&self) -> bool {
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

/// Refuse the operation when `network` is mainnet (or the preprod
/// staging environment, which holds real funds). Matches RFC §
/// `assert_not_mainnet — cross-cutting primitive`.
pub fn assert_not_mainnet(network: &NetworkConfig) -> anyhow::Result<()> {
    if network.is_mainnet() {
        anyhow::bail!(
            "operation refused — network `{}` is mainnet (chain_kind={}); \
             moonproof never issues fund-loss-class commands against mainnet",
            network.name,
            network.chain_kind
        );
    }
    Ok(())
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
    fn is_mainnet_flags_mainnet_and_preprod() {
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
        let pp = NetworkConfig {
            chain_kind: "preprod".to_owned(),
            ..mn.clone()
        };
        assert!(pp.is_mainnet());
        let local = NetworkConfig {
            chain_kind: "localdev".to_owned(),
            ..mn
        };
        assert!(!local.is_mainnet());
    }

    #[test]
    fn assert_not_mainnet_passes_for_localdev_and_rejects_mainnet() {
        let local = NetworkConfig {
            name: "localdev".to_owned(),
            indexer_http: String::new(),
            node_ws: String::new(),
            proof_server_url: None,
            proof_server_remote_url: None,
            network_id: NetworkId::Undeployed,
            chain_kind: "localdev".to_owned(),
        };
        assert!(assert_not_mainnet(&local).is_ok());
        let mn = NetworkConfig {
            chain_kind: "mainnet".to_owned(),
            ..local
        };
        let err = assert_not_mainnet(&mn).unwrap_err().to_string();
        assert!(err.contains("mainnet"), "{err}");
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
