//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/submit-insert-vk-tx.ts`.
//!
//! Builds and submits a transaction that installs a new verifier key
//! for `circuit_id` at the deployed contract at `contract_address`.
//!
//! # Pre-conditions (ported from TS `assertDefined` / `assertUndefined`)
//!
//! - A contract state MUST exist on-chain at `contract_address`.
//! - The circuit MUST NOT already have a verifier key set — insert is
//!   for new circuits; replacing an existing key is the
//!   `replaceContractOperation` path (not yet ported).
//! - A signing key for `contract_address` MUST be stored locally in
//!   the private-state provider — that's the current maintenance
//!   authority.

use midnight_coin_structure::contract::ContractAddress;
use midnight_ledger::structure::{ContractOperationVersionedVerifierKey, SingleUpdate};
use midnight_serialize::tagged_deserialize;
use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, ContractsError, Result};
use crate::fee_balancing::FeeBalancingConfig;
use crate::maintenance::{build_unproven_maintenance_tx, MaintenanceTxOptions};
#[cfg(test)]
use crate::providers::ErasedProviders;
use crate::providers::{PrivateStateProvider, Providers, PublicDataProvider};
use crate::submit_tx::{submit_tx, SubmitTxOptions};
use crate::types::{CircuitId, FinalizedTxData, VerifierKey};

/// Options for [`submit_insert_verifier_key_tx`].
pub struct SubmitInsertVerifierKeyTxOptions {
    pub contract_address: ContractAddress,
    pub circuit_id: CircuitId,
    pub new_vk: VerifierKey,
    pub current_time: midnight_base_crypto::time::Timestamp,
    pub network_id: String,
    pub fee_balancing: Option<FeeBalancingConfig>,
}

/// Construct + submit an insert-verifier-key transaction. Port of TS
/// `submitInsertVerifierKeyTx`.
pub async fn submit_insert_verifier_key_tx<R, C>(
    rng: &mut R,
    providers: &C,
    options: SubmitInsertVerifierKeyTxOptions,
) -> Result<FinalizedTxData>
where
    R: Rng + CryptoRng,
    C: Providers + ?Sized,
{
    // Pre-condition: contract state exists on-chain.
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

    // Pre-condition: circuit NOT already present — insert is for new
    // circuits only. Duplicate-insertion would fail the ledger's
    // apply step anyway, but we catch it locally for a cleaner error.
    let entry: midnight_onchain_runtime::state::EntryPointBuf =
        options.circuit_id.as_str().as_bytes().into();
    if on_chain_state.operations.get(&entry).is_some() {
        return Err(ContractRuntimeError::Provider {
            provider: "submit_insert_verifier_key_tx",
            message: format!(
                "Circuit '{}' is already defined for contract at address {} — use \
                 replace-verifier-key, not insert",
                options.circuit_id.as_str(),
                moonproof_runtime::state::contract_address_to_hex(&options.contract_address),
            ),
        });
    }

    // Pre-condition: signing key available locally.
    let signing_key = providers
        .private_state()
        .get_signing_key(&options.contract_address)
        .await?
        .ok_or_else(|| ContractRuntimeError::Provider {
            provider: "submit_insert_verifier_key_tx",
            message: format!(
                "Signing key for contract address {} not found — the caller is not \
                 the maintenance authority for this contract",
                moonproof_runtime::state::contract_address_to_hex(&options.contract_address),
            ),
        })?;

    // Decode the tagged-serialized verifier-key bytes the caller
    // supplied into the ledger-typed `VerifierKey`, then wrap in the
    // version the ledger expects.
    let ledger_vk: midnight_transient_crypto::proofs::VerifierKey =
        tagged_deserialize(&mut options.new_vk.as_bytes()).map_err(|e| {
            ContractRuntimeError::Deserialize {
                context: "submit_insert_verifier_key_tx::tagged_deserialize(VerifierKey)",
                source: e,
            }
        })?;
    let versioned_vk = ContractOperationVersionedVerifierKey::V3(ledger_vk);

    // Build + sign the unproven maintenance tx.
    let unproven_tx = build_unproven_maintenance_tx(
        rng,
        MaintenanceTxOptions {
            contract_address: options.contract_address,
            on_chain_state: &on_chain_state,
            signing_key: &signing_key,
            updates: vec![SingleUpdate::VerifierKeyInsert(entry, versioned_vk)],
            current_time: options.current_time,
            network_id: options.network_id,
            fee_balancing: options.fee_balancing,
        },
    )?;

    // Drive the standard prove→balance→submit pipeline.
    let submit_opts = SubmitTxOptions {
        unproven_tx,
        circuit_ids: Some(vec![options.circuit_id]),
        prove_config: crate::providers::ProveTxConfig::default(),
        ttl_ms: None,
    };
    let finalized = submit_tx(providers, submit_opts).await?;
    if !finalized.status.is_success() {
        return Err(ContractRuntimeError::Contracts(
            ContractsError::insert_verifier_key_tx_failed(finalized),
        ));
    }
    Ok(finalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{
        contract_state_with_committee, counter_vk_bytes, dummy_address, scripted_providers,
    };
    use crate::types::TxStatus;
    use midnight_base_crypto::signatures::SigningKey;
    use midnight_base_crypto::time::Timestamp;
    use rand::rngs::StdRng;
    use rand::SeedableRng;

    fn providers(
        signing_key: Option<SigningKey>,
        state: Option<
            midnight_onchain_runtime::state::ContractState<midnight_storage::db::InMemoryDB>,
        >,
        status: TxStatus,
    ) -> ErasedProviders {
        scripted_providers(signing_key, state, status).0
    }

    /// ports: submit-insert-vk-tx.test.ts::should successfully submit insert verifier key transaction
    #[tokio::test]
    async fn happy_path_returns_finalized_tx_data() {
        let sk = SigningKey::from_bytes(&[0x33u8; 32]).unwrap();
        let state = contract_state_with_committee(&sk, "increment", /*circuit_present*/ false);
        let providers = providers(Some(sk.clone()), Some(state), TxStatus::SucceedEntirely);
        let new_vk = counter_vk_bytes().await;
        let mut rng = StdRng::seed_from_u64(0x100);
        let finalized = submit_insert_verifier_key_tx(
            &mut rng,
            &providers,
            SubmitInsertVerifierKeyTxOptions {
                contract_address: dummy_address(),
                circuit_id: CircuitId::new("brand-new-circuit"),
                new_vk,
                current_time: Timestamp::from_secs(0),
                network_id: "local-test".into(),
                fee_balancing: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(finalized.status, TxStatus::SucceedEntirely);
    }

    /// ports: submit-insert-vk-tx.test.ts::should throw InsertVerifierKeyTxFailedError when transaction fails
    #[tokio::test]
    async fn submit_failure_returns_insert_verifier_key_tx_failed() {
        let sk = SigningKey::from_bytes(&[0x33u8; 32]).unwrap();
        let state = contract_state_with_committee(&sk, "increment", /*circuit_present*/ false);
        let providers = providers(Some(sk.clone()), Some(state), TxStatus::FailEntirely);
        let new_vk = counter_vk_bytes().await;
        let mut rng = StdRng::seed_from_u64(0x100);
        let err = submit_insert_verifier_key_tx(
            &mut rng,
            &providers,
            SubmitInsertVerifierKeyTxOptions {
                contract_address: dummy_address(),
                circuit_id: CircuitId::new("brand-new-circuit"),
                new_vk,
                current_time: Timestamp::from_secs(0),
                network_id: "local-test".into(),
                fee_balancing: None,
            },
        )
        .await
        .unwrap_err();
        matches!(
            err,
            ContractRuntimeError::Contracts(ContractsError::InsertVerifierKeyTxFailed { .. })
        );
        assert!(format!("{err}").contains("InsertVerifierKeyTxFailedError"));
    }

    /// Pre-condition coverage exercising the "circuit already
    /// present → reject before submission" branch the TS port doesn't
    /// test directly but the Rust port surfaces for cleaner diagnostics
    /// (the underlying ledger `apply` would fail anyway).
    #[tokio::test]
    async fn pre_condition_existing_circuit_rejects_before_submission() {
        let sk = SigningKey::from_bytes(&[0x33u8; 32]).unwrap();
        let state = contract_state_with_committee(&sk, "increment", /*circuit_present*/ true);
        let providers = providers(Some(sk.clone()), Some(state), TxStatus::SucceedEntirely);
        let new_vk = counter_vk_bytes().await;
        let mut rng = StdRng::seed_from_u64(0x100);
        let err = submit_insert_verifier_key_tx(
            &mut rng,
            &providers,
            SubmitInsertVerifierKeyTxOptions {
                contract_address: dummy_address(),
                // The circuit fixture pre-populates "increment".
                circuit_id: CircuitId::new("increment"),
                new_vk,
                current_time: Timestamp::from_secs(0),
                network_id: "local-test".into(),
                fee_balancing: None,
            },
        )
        .await
        .unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("already defined"), "{msg}");
    }

    /// Pre-condition coverage: missing on-chain state.
    #[tokio::test]
    async fn pre_condition_missing_on_chain_state_returns_not_found() {
        let sk = SigningKey::from_bytes(&[0x33u8; 32]).unwrap();
        let providers = providers(Some(sk.clone()), None, TxStatus::SucceedEntirely);
        let new_vk = counter_vk_bytes().await;
        let mut rng = StdRng::seed_from_u64(0x100);
        let err = submit_insert_verifier_key_tx(
            &mut rng,
            &providers,
            SubmitInsertVerifierKeyTxOptions {
                contract_address: dummy_address(),
                circuit_id: CircuitId::new("brand-new-circuit"),
                new_vk,
                current_time: Timestamp::from_secs(0),
                network_id: "local-test".into(),
                fee_balancing: None,
            },
        )
        .await
        .unwrap_err();
        matches!(err, ContractRuntimeError::NotFound(_));
    }

    /// Pre-condition coverage: missing local signing key.
    #[tokio::test]
    async fn pre_condition_missing_signing_key_returns_provider_error() {
        let sk = SigningKey::from_bytes(&[0x33u8; 32]).unwrap();
        let state = contract_state_with_committee(&sk, "increment", /*circuit_present*/ false);
        let providers = providers(None, Some(state), TxStatus::SucceedEntirely);
        let new_vk = counter_vk_bytes().await;
        let mut rng = StdRng::seed_from_u64(0x100);
        let err = submit_insert_verifier_key_tx(
            &mut rng,
            &providers,
            SubmitInsertVerifierKeyTxOptions {
                contract_address: dummy_address(),
                circuit_id: CircuitId::new("brand-new-circuit"),
                new_vk,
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
