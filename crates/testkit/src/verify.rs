//! Whether a deployed contract runs the circuits a local build compiled:
//! each of the artifact's verifier keys against the one on chain.

use moonproof_contracts::providers::{IndexerPublicDataProvider, PublicDataProvider};
use moonproof_contracts::types::{CircuitId, ContractAddress};
use moonproof_ledger::base_crypto::hash::HashOutput;
use serde::Serialize;

use crate::artifact::Artifact;
use crate::effects::hex;
use crate::error::{Error, Result};

/// How a deployment's verifier keys compare with a build's.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Verification {
    pub address: String,
    /// Circuits whose on-chain key is the build's.
    pub matched: Vec<String>,
    /// Circuits missing on chain or with another key.
    pub mismatched: Vec<String>,
    pub ok: bool,
}

/// Compare the contract deployed at `address`, as the indexer at
/// `indexer_http` reports it, with `artifact`'s verifier keys.
///
/// # Errors
///
/// When the build lacks a key for one of its circuits, or the indexer
/// does not answer or has no contract at `address`.
pub async fn verify_deployment(
    artifact: &Artifact,
    address: [u8; 32],
    indexer_http: &str,
) -> Result<Verification> {
    let fail = |message: String| Error::Verify {
        contract: artifact.name().to_owned(),
        message,
    };
    let mut local = Vec::new();
    for circuit in &artifact.constructor().register_operations {
        let key = artifact.verifier_keys().get(circuit).ok_or_else(|| {
            fail(format!(
                "the build has no verifier key for `{circuit}`: run `moonproof build`"
            ))
        })?;
        local.push((CircuitId::new(circuit.clone()), key.clone()));
    }
    let indexer =
        IndexerPublicDataProvider::new(indexer_http).map_err(|e| fail(format!("indexer: {e}")))?;
    let on_chain = indexer
        .query_contract_state(&ContractAddress(HashOutput(address)), None)
        .await
        .map_err(|e| fail(format!("querying the contract: {e}")))?
        .ok_or_else(|| fail(format!("no contract is deployed at {}", hex(&address))))?;
    let (mut matched, mut mismatched) = (Vec::new(), Vec::new());
    for (id, key) in &local {
        let name = id.as_str().to_owned();
        match moonproof_contracts::verify_contract_state(
            std::slice::from_ref(&(id.clone(), key.clone())),
            &on_chain,
        ) {
            Ok(()) => matched.push(name),
            Err(_) => mismatched.push(name),
        }
    }
    Ok(Verification {
        address: hex(&address),
        ok: mismatched.is_empty(),
        matched,
        mismatched,
    })
}
