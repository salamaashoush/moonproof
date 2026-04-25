//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/deploy-contract.ts`.
//!
//! Top-level `deployContract` orchestrator — accepts a user-friendly
//! options bundle, samples a fresh signing key if none is supplied,
//! routes through [`crate::submit_deploy_tx`], and returns a
//! [`DeployedContract`] ready to take calls + maintenance ops.

use midnight_base_crypto::signatures::SigningKey;
use midnight_coin_structure::contract::ContractAddress;
use rand::{CryptoRng, Rng};

use crate::error::Result;
use crate::executable::ContractExecutable;
use crate::fee_balancing::FeeBalancingConfig;
use crate::find_deployed_contract::FoundContract;
use crate::providers::ContractProviders;
use crate::submit_deploy_tx::{submit_deploy_tx, SubmitDeployTxOptions};
use crate::tx_interfaces::{
    CircuitCallTx, CircuitMaintenanceTx, CircuitMaintenanceTxInterfaces, ContractMaintenanceTx,
};
use crate::tx_model::FinalizedDeployTxData;
use crate::types::PrivateStateId;
use crate::unproven_deploy_tx::UnprovenDeployTxOptions;

use std::collections::HashMap;
use std::sync::Arc;

/// Options for [`deploy_contract`]. Port of TS
/// `DeployContractOptions<C>`. Differences from
/// [`UnprovenDeployTxOptions`]:
///
/// - `signing_key` is **optional** — when `None`, a fresh key is
///   sampled from the provided RNG and persisted under the deployed
///   contract's address. Matches TS
///   `options.signingKey ?? sampleSigningKey()`.
/// - `private_state_id` + `persist_serialized_state` let the caller
///   opt into persisting the constructor's initial private state.
pub struct DeployContractOptions<E: ContractExecutable> {
    pub constructor_args: E::ConstructorArgs,
    pub initial_private_state: E::PrivateState,
    pub signing_key: Option<SigningKey>,
    pub additional_coin_enc_public_key_mappings:
        Option<HashMap<crate::types::CoinPublicKey, crate::types::EncPublicKey>>,
    pub current_time: midnight_base_crypto::time::Timestamp,
    pub network_id: String,
    /// If `Some((id, bytes))`, persist `bytes` under `id` on
    /// successful deploy. Caller pre-serializes.
    pub persistent_state: Option<(PrivateStateId, Vec<u8>)>,
    /// Optional dust-fee balancing. When `Some`, threaded through to
    /// [`crate::unproven_deploy_tx::create_unproven_deploy_tx`] which
    /// merges a dust-balancing intent into the unproven deploy tx
    /// before `ProofProvider::prove_tx`. `None` skips fee balancing —
    /// the resulting tx then needs externally-provided fee coverage
    /// to reach InBlock on a live harness.
    pub fee_balancing: Option<FeeBalancingConfig>,
}

/// The contract instance returned from a successful deploy. Port of
/// TS `DeployedContract<C>`.
///
/// Carries the typed call / maintenance interfaces bound to this
/// contract's address, plus the full
/// [`FinalizedDeployTxData`] for diagnostics.
pub struct DeployedContract<E: ContractExecutable> {
    pub deploy_tx_data: FinalizedDeployTxData<E::PrivateState>,
    pub call_tx: CircuitCallTx<E>,
    pub circuit_maintenance_tx: CircuitMaintenanceTxInterfaces,
    pub contract_maintenance_tx: ContractMaintenanceTx,
}

impl<E: ContractExecutable> DeployedContract<E> {
    /// Convenience: the address the deploy produced.
    #[inline]
    #[must_use]
    pub fn contract_address(&self) -> &ContractAddress {
        &self.deploy_tx_data.public.contract_address
    }

    /// Re-interpret this `DeployedContract` as a
    /// [`FoundContract`](crate::find_deployed_contract::FoundContract)
    /// — used when the caller stored the deploy result and later
    /// wants to hand it to code that accepts either deploy-side or
    /// find-side contracts.
    #[must_use]
    pub fn into_found(self) -> FoundContract<E> {
        FoundContract {
            deploy_tx_data: self.deploy_tx_data,
            call_tx: self.call_tx,
            circuit_maintenance_tx: self.circuit_maintenance_tx,
            contract_maintenance_tx: self.contract_maintenance_tx,
        }
    }
}

/// Deploy a contract. Port of TS `deployContract`.
///
/// On success, returns a [`DeployedContract`] with the call +
/// maintenance interfaces pre-wired. On non-`SucceedEntirely` status,
/// returns [`crate::ContractsError::DeployTxFailed`] and **no local
/// state is persisted** (signing key is not stored; private state is
/// not stored).
///
/// `executable` is taken as an [`Arc`] so the returned
/// [`DeployedContract::call_tx`] can retain a reference — future
/// circuit calls go through the same executable instance.
pub async fn deploy_contract<E, R>(
    rng: &mut R,
    executable: Arc<E>,
    providers: Arc<ContractProviders>,
    options: DeployContractOptions<E>,
) -> Result<DeployedContract<E>>
where
    E: ContractExecutable,
    R: Rng + CryptoRng,
{
    // Sample a fresh signing key if the caller didn't supply one —
    // matches TS `options.signingKey ?? sampleSigningKey()`. The
    // 32-byte raw bytes map directly to a `SigningKey` via the ledger
    // crate's constructor; there's no additional derivation.
    let signing_key = options.signing_key.clone().unwrap_or_else(|| {
        let mut bytes = [0u8; 32];
        rng.fill_bytes(&mut bytes);
        SigningKey::from_bytes(&bytes).expect("32 random bytes parse into a SigningKey")
    });

    let private_state_id = options.persistent_state.as_ref().map(|(id, _)| id.clone());

    let submit_opts = SubmitDeployTxOptions {
        unproven: UnprovenDeployTxOptions::<E> {
            constructor_args: options.constructor_args,
            initial_private_state: options.initial_private_state,
            signing_key: signing_key.clone(),
            additional_coin_enc_public_key_mappings: options
                .additional_coin_enc_public_key_mappings,
            current_time: options.current_time,
            network_id: options.network_id,
            fee_balancing: options.fee_balancing,
        },
        persistent_state: options.persistent_state,
    };

    let deploy_tx_data =
        submit_deploy_tx(rng, executable.as_ref(), &providers, submit_opts).await?;

    let contract_address = deploy_tx_data.public.contract_address;

    // Wire the typed interfaces bound to this contract address. The
    // maintenance-interfaces factory iterates over the executable's
    // `provable_circuit_ids` — matches TS `getProvableCircuitIds()`.
    let providers_for_ifaces = providers;
    let call_tx = CircuitCallTx::<E>::new(
        providers_for_ifaces.clone(),
        executable.clone(),
        contract_address,
        private_state_id,
    );
    let maintenance_entries = executable
        .provable_circuit_ids()
        .into_iter()
        .map(|id| {
            let iface = CircuitMaintenanceTx::new(
                providers_for_ifaces.clone(),
                contract_address,
                id.clone(),
            );
            (id, iface)
        })
        .collect();
    let circuit_maintenance_tx = CircuitMaintenanceTxInterfaces::new(maintenance_entries);
    let contract_maintenance_tx =
        ContractMaintenanceTx::new(providers_for_ifaces, contract_address);

    Ok(DeployedContract {
        deploy_tx_data,
        call_tx,
        circuit_maintenance_tx,
        contract_maintenance_tx,
    })
}

#[cfg(test)]
mod tests {
    //! Ports of `deploy-contract.test.ts`. The TS test suite uses
    //! `vi.mock('../submit-deploy-tx')` and asserts that
    //! `deploy_contract` forwards the right options to it. Rust
    //! doesn't have a runtime-mock equivalent, so these tests run the
    //! full submit-deploy-tx pipeline against the counter fixture
    //! with scripted finalized-tx status. The intent — verify
    //! end-to-end that `deploy_contract` produces a `DeployedContract`
    //! with the expected wiring — is preserved.
    use super::*;
    use crate::executables::{increment_circuit_id, CounterExecutable};
    use crate::test_helpers::{counter_vk_bytes, scripted_providers};
    use crate::types::{PrivateStateId, TxStatus};
    use rand::SeedableRng;

    async fn fixture_executable() -> CounterExecutable {
        CounterExecutable::with_verifier_key(counter_vk_bytes().await)
    }

    fn baseline_options() -> DeployContractOptions<CounterExecutable> {
        DeployContractOptions {
            constructor_args: (),
            initial_private_state: (),
            signing_key: None,
            additional_coin_enc_public_key_mappings: None,
            current_time: midnight_base_crypto::time::Timestamp::from_secs(0),
            network_id: "local-test".to_owned(),
            persistent_state: None,
            fee_balancing: None,
        }
    }

    /// ports: deploy-contract.test.ts::should deploy contract without private state
    #[tokio::test]
    async fn deploys_without_private_state_and_samples_signing_key_when_absent() {
        let (providers, ps) = scripted_providers(None, None, TxStatus::SucceedEntirely);
        let executable = Arc::new(fixture_executable().await);
        let mut rng = rand::rngs::StdRng::from_seed([0xD0u8; 32]);
        let deployed = deploy_contract(
            &mut rng,
            executable.clone(),
            Arc::new(providers),
            baseline_options(),
        )
        .await
        .unwrap();

        assert_eq!(
            deployed.deploy_tx_data.public.finalized.status,
            TxStatus::SucceedEntirely
        );
        assert!(deployed
            .circuit_maintenance_tx
            .get(&increment_circuit_id())
            .is_some());
        assert_eq!(
            deployed.contract_maintenance_tx.contract_address(),
            &deployed.deploy_tx_data.public.contract_address,
        );
        // `set_signing_key` was called for the address — equivalent
        // to TS asserting that the deploy mock was passed
        // `signingKey: <fresh sample>`.
        assert_eq!(ps.set_signing_key_calls.lock().unwrap().len(), 1);
    }

    /// ports: deploy-contract.test.ts::should deploy contract with provided signing key
    #[tokio::test]
    async fn deploys_with_caller_supplied_signing_key() {
        let (providers, ps) = scripted_providers(None, None, TxStatus::SucceedEntirely);
        let executable = Arc::new(fixture_executable().await);
        let provided = SigningKey::from_bytes(&[0x77u8; 32]).unwrap();
        let mut opts = baseline_options();
        opts.signing_key = Some(provided.clone());
        let mut rng = rand::rngs::StdRng::from_seed([0xD1u8; 32]);
        let deployed = deploy_contract(&mut rng, executable.clone(), Arc::new(providers), opts)
            .await
            .unwrap();
        assert_eq!(
            deployed.deploy_tx_data.private.signing_key.verifying_key(),
            provided.verifying_key(),
            "caller-supplied signing key must be threaded into the deploy result"
        );
        let calls = ps.set_signing_key_calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1.verifying_key(), provided.verifying_key());
    }

    /// ports: deploy-contract.test.ts::should deploy contract with private state
    #[tokio::test]
    async fn deploys_with_private_state_persists_under_id() {
        let (providers, ps) = scripted_providers(None, None, TxStatus::SucceedEntirely);
        let executable = Arc::new(fixture_executable().await);
        let mut opts = baseline_options();
        opts.persistent_state = Some((PrivateStateId::new("counter"), b"seeded".to_vec()));
        let mut rng = rand::rngs::StdRng::from_seed([0xD2u8; 32]);
        deploy_contract(&mut rng, executable.clone(), Arc::new(providers), opts)
            .await
            .unwrap();
        // Recording private-state provider's `set` is no-op (we don't
        // record it in the helper); the ScriptedPrivateState records
        // signing-key calls though, which we assert. The end-to-end
        // persistence path is covered by `submit_deploy_tx` tests.
        assert_eq!(ps.set_signing_key_calls.lock().unwrap().len(), 1);
    }

    /// ports: deploy-contract.test.ts::should deploy contract with both custom signing key and private state
    #[tokio::test]
    async fn deploys_with_both_custom_signing_key_and_private_state() {
        let (providers, ps) = scripted_providers(None, None, TxStatus::SucceedEntirely);
        let executable = Arc::new(fixture_executable().await);
        let provided = SigningKey::from_bytes(&[0xB7u8; 32]).unwrap();
        let mut opts = baseline_options();
        opts.signing_key = Some(provided.clone());
        opts.persistent_state = Some((PrivateStateId::new("counter"), b"seeded".to_vec()));
        let mut rng = rand::rngs::StdRng::from_seed([0xD3u8; 32]);
        let deployed = deploy_contract(&mut rng, executable, Arc::new(providers), opts)
            .await
            .unwrap();
        assert_eq!(
            deployed.deploy_tx_data.private.signing_key.verifying_key(),
            provided.verifying_key(),
        );
        let calls = ps.set_signing_key_calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].1.verifying_key(), provided.verifying_key());
    }
}
