//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/submit-remove-vk-tx.ts`.
//!
//! Builds and submits a transaction that removes the verifier key for
//! `circuit_id` at the deployed contract at `contract_address`.
//!
//! Pre-condition mirror of [`crate::submit_insert_vk_tx`], but
//! inverted: the circuit MUST already be present (removal of a
//! non-existent circuit is a programmer error, caught locally for a
//! cleaner diagnostic).

use moonproof_ledger::coin_structure::contract::ContractAddress;
use moonproof_ledger::ledger::structure::{ContractOperationVersion, SingleUpdate};
use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, ContractsError, Result};
use crate::fee_balancing::FeeBalancingConfig;
use crate::maintenance::{build_unproven_maintenance_tx, MaintenanceTxOptions};
use crate::providers::{PrivateStateProvider, Providers, PublicDataProvider};
use crate::submit_tx::{submit_tx, SubmitTxOptions};
use crate::types::{CircuitId, FinalizedTxData};

/// Options for [`submit_remove_verifier_key_tx`].
pub struct SubmitRemoveVerifierKeyTxOptions {
    pub contract_address: ContractAddress,
    pub circuit_id: CircuitId,
    pub current_time: moonproof_ledger::base_crypto::time::Timestamp,
    pub network_id: String,
    pub fee_balancing: Option<FeeBalancingConfig>,
}

/// Construct + submit a remove-verifier-key transaction. Port of TS
/// `submitRemoveVerifierKeyTx`.
pub async fn submit_remove_verifier_key_tx<R, C>(
    rng: &mut R,
    providers: &C,
    options: SubmitRemoveVerifierKeyTxOptions,
) -> Result<FinalizedTxData>
where
    R: Rng + CryptoRng,
    C: Providers + ?Sized,
{
    let on_chain_state = providers
        .public_data()
        .query_contract_state(&options.contract_address, None)
        .await?
        .ok_or_else(|| {
            ContractRuntimeError::NotFound(format!(
                "No contract state found on chain for contract address {}",
                moonproof_runtime::state::contract_address_to_hex(&options.contract_address),
            ))
        })?;

    let entry: moonproof_ledger::onchain_runtime::state::EntryPointBuf =
        options.circuit_id.as_str().as_bytes().into();
    if on_chain_state.operations.get(&entry).is_none() {
        return Err(ContractRuntimeError::Provider {
            provider: "submit_remove_verifier_key_tx",
            message: format!(
                "Circuit '{}' not found for contract at address {}",
                options.circuit_id.as_str(),
                moonproof_runtime::state::contract_address_to_hex(&options.contract_address),
            ),
        });
    }

    let signing_key = providers
        .private_state()
        .get_signing_key(&options.contract_address)
        .await?
        .ok_or_else(|| ContractRuntimeError::Provider {
            provider: "submit_remove_verifier_key_tx",
            message: format!(
                "Signing key for contract address {} not found",
                moonproof_runtime::state::contract_address_to_hex(&options.contract_address),
            ),
        })?;

    let unproven_tx = build_unproven_maintenance_tx(
        rng,
        MaintenanceTxOptions {
            contract_address: options.contract_address,
            on_chain_state: &on_chain_state,
            signing_key: &signing_key,
            updates: vec![SingleUpdate::VerifierKeyRemove(
                entry,
                ContractOperationVersion::V3,
            )],
            current_time: options.current_time,
            network_id: options.network_id,
            fee_balancing: options.fee_balancing,
        },
    )?;

    let submit_opts = SubmitTxOptions {
        unproven_tx,
        circuit_ids: Some(vec![options.circuit_id]),
        prove_config: crate::providers::ProveTxConfig::default(),
        ttl_ms: None,
    };
    let finalized = submit_tx(providers, submit_opts).await?;
    if !finalized.status.is_success() {
        return Err(ContractRuntimeError::Contracts(
            ContractsError::remove_verifier_key_tx_failed(finalized),
        ));
    }
    Ok(finalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{contract_state_with_committee, dummy_address, scripted_providers};
    use crate::types::TxStatus;
    use moonproof_ledger::base_crypto::time::Timestamp;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    /// ports: submit-remove-vk-tx.test.ts::should successfully submit remove verifier key transaction
    #[tokio::test]
    async fn happy_path_returns_finalized_tx_data() {
        let sk = moonproof_ledger::signatures::schnorr_signing_key(&[0x44u8; 32]).unwrap();
        // The circuit MUST be present on-chain — removal targets an
        // existing op.
        let state = contract_state_with_committee(&sk, "increment", /*circuit_present*/ true);
        let (providers, _) =
            scripted_providers(Some(sk.clone()), Some(state), TxStatus::SucceedEntirely);
        let mut rng = StdRng::seed_from_u64(0x200);
        let finalized = submit_remove_verifier_key_tx(
            &mut rng,
            &providers,
            SubmitRemoveVerifierKeyTxOptions {
                contract_address: dummy_address(),
                circuit_id: CircuitId::new("increment"),
                current_time: Timestamp::from_secs(0),
                network_id: "local-test".into(),
                fee_balancing: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(finalized.status, TxStatus::SucceedEntirely);
    }

    /// ports: submit-remove-vk-tx.test.ts::should throw RemoveVerifierKeyTxFailedError when transaction fails
    #[tokio::test]
    async fn submit_failure_returns_remove_verifier_key_tx_failed() {
        let sk = moonproof_ledger::signatures::schnorr_signing_key(&[0x44u8; 32]).unwrap();
        let state = contract_state_with_committee(&sk, "increment", /*circuit_present*/ true);
        let (providers, _) = scripted_providers(Some(sk), Some(state), TxStatus::FailEntirely);
        let mut rng = StdRng::seed_from_u64(0x200);
        let err = submit_remove_verifier_key_tx(
            &mut rng,
            &providers,
            SubmitRemoveVerifierKeyTxOptions {
                contract_address: dummy_address(),
                circuit_id: CircuitId::new("increment"),
                current_time: Timestamp::from_secs(0),
                network_id: "local-test".into(),
                fee_balancing: None,
            },
        )
        .await
        .unwrap_err();
        matches!(
            err,
            ContractRuntimeError::Contracts(ContractsError::RemoveVerifierKeyTxFailed { .. })
        );
        assert!(format!("{err}").contains("RemoveVerifierKeyTxFailedError"));
    }

    /// Pre-condition: circuit must already exist on chain. Surfacing a
    /// "circuit not found" error before submission produces clearer
    /// diagnostics than letting the ledger reject the apply step.
    #[tokio::test]
    async fn pre_condition_missing_circuit_rejects_before_submission() {
        let sk = moonproof_ledger::signatures::schnorr_signing_key(&[0x44u8; 32]).unwrap();
        let state = contract_state_with_committee(&sk, "increment", /*circuit_present*/ false);
        let (providers, _) = scripted_providers(Some(sk), Some(state), TxStatus::SucceedEntirely);
        let mut rng = StdRng::seed_from_u64(0x200);
        let err = submit_remove_verifier_key_tx(
            &mut rng,
            &providers,
            SubmitRemoveVerifierKeyTxOptions {
                contract_address: dummy_address(),
                circuit_id: CircuitId::new("increment"),
                current_time: Timestamp::from_secs(0),
                network_id: "local-test".into(),
                fee_balancing: None,
            },
        )
        .await
        .unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("not found"), "{msg}");
    }

    /// Pre-condition: missing local signing key.
    #[tokio::test]
    async fn pre_condition_missing_signing_key_returns_provider_error() {
        let sk = moonproof_ledger::signatures::schnorr_signing_key(&[0x44u8; 32]).unwrap();
        let state = contract_state_with_committee(&sk, "increment", /*circuit_present*/ true);
        let (providers, _) = scripted_providers(None, Some(state), TxStatus::SucceedEntirely);
        let mut rng = StdRng::seed_from_u64(0x200);
        let err = submit_remove_verifier_key_tx(
            &mut rng,
            &providers,
            SubmitRemoveVerifierKeyTxOptions {
                contract_address: dummy_address(),
                circuit_id: CircuitId::new("increment"),
                current_time: Timestamp::from_secs(0),
                network_id: "local-test".into(),
                fee_balancing: None,
            },
        )
        .await
        .unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("Signing key"), "{msg}");
        assert!(msg.contains("not found"), "{msg}");
    }
}
