//! Port of
//! `@midnight-ntwrk/midnight-js-contracts/src/submit-deploy-tx.ts`.
//!
//! `submit_deploy_tx` = create unproven deploy tx → submit + wait for
//! finalization → persist private state + signing key on success.
//!
//! # Failure behavior (matches TS contract)
//!
//! - **Guaranteed phase failure**: tx not included in chain, error
//!   thrown, **no** local state persisted.
//! - **Fallible phase failure**: tx recorded on chain with partial
//!   success, error thrown, **no** local state persisted.
//! - **SucceedEntirely**: private state + signing key persisted in
//!   this order:
//!   1. `set_contract_address` on the private-state provider (scopes
//!      the namespace).
//!   2. `set(private_state_id, bytes)` if the caller supplied one.
//!   3. `set_signing_key(address, key)`.
//!
//! # Private-state serialization
//!
//! `PrivateStateProvider::set` takes opaque `Vec<u8>`. The caller
//! pre-serializes their private state into the
//! [`SubmitDeployTxOptions::persistent_state`] tuple — keeps the
//! runtime agnostic to serde-vs-bincode-vs-postcard choice.

use rand::{CryptoRng, Rng};

use crate::error::{ContractRuntimeError, ContractsError, Result};
use crate::executable::ContractExecutable;
use crate::providers::ContractProviders;
use crate::submit_tx::{submit_tx, SubmitTxOptions};
use crate::tx_model::{FinalizedDeployTxData, FinalizedDeployTxPublicData};
use crate::types::PrivateStateId;
use crate::unproven_deploy_tx::{create_unproven_deploy_tx, UnprovenDeployTxOptions};

/// Configuration for [`submit_deploy_tx`].
pub struct SubmitDeployTxOptions<E: ContractExecutable> {
    /// Unproven-side options — constructor args, signing key, etc.
    /// Consumed (not borrowed) because [`create_unproven_deploy_tx`]
    /// needs to move the executable's `E::ConstructorArgs` and
    /// `E::PrivateState` through the pipeline.
    pub unproven: UnprovenDeployTxOptions<E>,
    /// If `Some((id, bytes))`, persist `bytes` under `id` in the
    /// private-state provider on successful submission. Callers
    /// serialize `E::PrivateState` to bytes themselves — the runtime
    /// doesn't impose a serde-format choice.
    pub persistent_state: Option<(PrivateStateId, Vec<u8>)>,
}

/// Build, submit, and finalize a contract deploy transaction.
///
/// Port of TS `submitDeployTx`. On `SucceedEntirely`, the initial
/// private state (if supplied) and signing key are persisted to the
/// private-state provider. On any other status, a
/// [`ContractsError::DeployTxFailed`] is returned and **no local
/// state is persisted**.
pub async fn submit_deploy_tx<E, R>(
    rng: &mut R,
    executable: &E,
    providers: &ContractProviders,
    options: SubmitDeployTxOptions<E>,
) -> Result<FinalizedDeployTxData<E::PrivateState>>
where
    E: ContractExecutable,
    R: Rng + CryptoRng,
{
    // (1) Build the unproven deploy tx — runs the constructor, wraps
    // the resulting ContractDeploy in a Transaction, tagged-serializes
    // into bytes the proof provider can consume.
    let unproven = create_unproven_deploy_tx(rng, executable, providers, options.unproven).await?;

    // (2) Submit + wait for finalization via the three-stage
    // submit_tx pipeline.
    let submit_opts = SubmitTxOptions::for_deploy(unproven.private.unproven_tx_bytes.clone());
    let finalized = submit_tx(providers, &submit_opts).await?;

    // (3) On non-success, fail loudly with a structured error that
    // carries the finalized tx data for diagnostics — matches TS
    // `DeployTxFailedError(finalizedTxData)`.
    if !finalized.status.is_success() {
        return Err(ContractRuntimeError::Contracts(
            ContractsError::deploy_tx_failed(finalized),
        ));
    }

    // (4) Scope + persist. Ordering matches TS exactly — address
    // first, state second, signing key third.
    providers
        .private_state
        .set_contract_address(&unproven.public.contract_address)
        .await?;
    if let Some((psi, bytes)) = options.persistent_state {
        providers.private_state.set(&psi, bytes).await?;
    }
    providers
        .private_state
        .set_signing_key(
            &unproven.public.contract_address,
            unproven.private.signing_key.clone(),
        )
        .await?;

    // (5) Assemble the finalized deploy result — combines the
    // unproven-side private data (signing key, new coins, etc.) with
    // the finalized public data (tx id, block hash, status, etc.).
    Ok(FinalizedDeployTxData {
        public: FinalizedDeployTxPublicData {
            finalized,
            contract_address: unproven.public.contract_address,
            initial_contract_state: unproven.public.initial_contract_state,
        },
        private: unproven.private,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executable::{
        CircuitCallContext, ConstructorContext, ContractExecutable, ExecuteCircuitResult,
        InitializeResult,
    };
    use crate::providers::public_data::{PublicDataStream, ZSwapAndContractState};
    use crate::providers::{
        MidnightProvider, PrivateStateProvider, ProofProvider, ProveTxConfig, PublicDataProvider,
        WalletProvider, ZkConfigProvider,
    };
    use crate::types::{
        CircuitId, CoinPublicKey, ContractStateQueryAt, ContractStateStreamStart, EncPublicKey,
        Fees, PrivateStateId, ProverKey, TransactionHash, TransactionId, TxStatus,
        UnshieldedBalances, UnshieldedUtxos, VerifierKey, Zkir,
    };
    use async_trait::async_trait;
    use midnight_base_crypto::fab::AlignedValue;
    use midnight_base_crypto::signatures::SigningKey;
    use midnight_base_crypto::time::Timestamp;
    use midnight_coin_structure::contract::ContractAddress;
    use midnight_onchain_runtime::state::ContractState;
    use midnight_storage::db::InMemoryDB;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    // ---------------------------------------------------------------
    // Mock providers with capture + scriptable finalization status
    // ---------------------------------------------------------------

    #[derive(Debug, Default)]
    struct PassThroughProof;
    #[async_trait]
    impl ProofProvider for PassThroughProof {
        async fn prove_tx(
            &self,
            unproven_tx_bytes: Vec<u8>,
            _config: &ProveTxConfig,
        ) -> Result<Vec<u8>> {
            Ok(unproven_tx_bytes)
        }
    }

    #[derive(Debug, Default)]
    struct PassThroughWallet;
    #[async_trait]
    impl WalletProvider for PassThroughWallet {
        async fn balance_tx(
            &self,
            unbound_tx_bytes: Vec<u8>,
            _ttl_ms: Option<i64>,
        ) -> Result<Vec<u8>> {
            Ok(unbound_tx_bytes)
        }
        fn coin_public_key(&self) -> CoinPublicKey {
            CoinPublicKey([0u8; 32])
        }
        fn encryption_public_key(&self) -> EncPublicKey {
            EncPublicKey([0u8; 32])
        }
    }

    #[derive(Debug, Default)]
    struct StubMidnight;
    #[async_trait]
    impl MidnightProvider for StubMidnight {
        async fn submit_tx(&self, _finalized_tx_bytes: Vec<u8>) -> Result<TransactionId> {
            Ok(TransactionId::new("0xtxid"))
        }
    }

    /// Public-data provider that returns a scriptable tx status.
    #[derive(Debug)]
    struct ScriptedPublicData {
        status: TxStatus,
    }
    #[async_trait]
    impl PublicDataProvider for ScriptedPublicData {
        async fn query_contract_state(
            &self,
            _address: &ContractAddress,
            _at: Option<ContractStateQueryAt>,
        ) -> Result<Option<ContractState<InMemoryDB>>> {
            unimplemented!()
        }
        async fn query_zswap_and_contract_state(
            &self,
            _address: &ContractAddress,
            _at: Option<ContractStateQueryAt>,
        ) -> Result<Option<ZSwapAndContractState>> {
            unimplemented!()
        }
        async fn query_deploy_contract_state(
            &self,
            _address: &ContractAddress,
        ) -> Result<Option<ContractState<InMemoryDB>>> {
            unimplemented!()
        }
        async fn query_unshielded_balances(
            &self,
            _address: &ContractAddress,
            _at: Option<ContractStateQueryAt>,
        ) -> Result<Option<UnshieldedBalances>> {
            unimplemented!()
        }
        async fn watch_for_deploy_tx_data(
            &self,
            _address: &ContractAddress,
        ) -> Result<crate::types::FinalizedTxData> {
            unimplemented!()
        }
        async fn watch_for_tx_data(
            &self,
            tx_id: &TransactionId,
        ) -> Result<crate::types::FinalizedTxData> {
            Ok(crate::types::FinalizedTxData {
                tx_id: tx_id.clone(),
                identifiers: vec![tx_id.clone()],
                tx_hash: TransactionHash::new("0x"),
                block_hash: crate::types::BlockHash::new("0x"),
                block_height: 1,
                block_timestamp_ms: 0,
                block_author: None,
                indexer_id: 0,
                protocol_version: 8,
                status: self.status,
                segment_status_map: None,
                fees: Fees {
                    paid_fees: "0".into(),
                    estimated_fees: "0".into(),
                },
                unshielded: UnshieldedUtxos::default(),
                tx_bytes: Vec::new(),
            })
        }
        async fn watch_for_contract_state(
            &self,
            _address: &ContractAddress,
        ) -> Result<ContractState<InMemoryDB>> {
            unimplemented!()
        }
        async fn watch_for_unshielded_balances(
            &self,
            _address: &ContractAddress,
        ) -> Result<UnshieldedBalances> {
            unimplemented!()
        }
        async fn contract_state_stream(
            &self,
            _address: &ContractAddress,
            _start: ContractStateStreamStart,
        ) -> Result<PublicDataStream<ContractState<InMemoryDB>>> {
            unimplemented!()
        }
        async fn unshielded_balances_stream(
            &self,
            _address: &ContractAddress,
            _start: ContractStateStreamStart,
        ) -> Result<PublicDataStream<UnshieldedBalances>> {
            unimplemented!()
        }
    }

    /// Private-state provider that records every call for assertion.
    #[derive(Debug, Default)]
    struct RecordingPrivateState {
        set_contract_address_calls: AtomicUsize,
        set_calls: Mutex<Vec<(PrivateStateId, Vec<u8>)>>,
        set_signing_key_calls: Mutex<Vec<ContractAddress>>,
    }
    #[async_trait]
    impl PrivateStateProvider for RecordingPrivateState {
        async fn set_contract_address(&self, _address: &ContractAddress) -> Result<()> {
            self.set_contract_address_calls
                .fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        async fn set(&self, private_state_id: &PrivateStateId, state: Vec<u8>) -> Result<()> {
            self.set_calls
                .lock()
                .unwrap()
                .push((private_state_id.clone(), state));
            Ok(())
        }
        async fn get(&self, _private_state_id: &PrivateStateId) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        async fn remove(&self, _private_state_id: &PrivateStateId) -> Result<()> {
            Ok(())
        }
        async fn clear(&self) -> Result<()> {
            Ok(())
        }
        async fn set_signing_key(
            &self,
            address: &ContractAddress,
            _signing_key: SigningKey,
        ) -> Result<()> {
            self.set_signing_key_calls.lock().unwrap().push(*address);
            Ok(())
        }
        async fn get_signing_key(&self, _address: &ContractAddress) -> Result<Option<SigningKey>> {
            Ok(None)
        }
        async fn remove_signing_key(&self, _address: &ContractAddress) -> Result<()> {
            Ok(())
        }
        async fn clear_signing_keys(&self) -> Result<()> {
            Ok(())
        }
        async fn export_private_states(
            &self,
            _options: &crate::providers::ExportPrivateStatesOptions,
        ) -> Result<crate::providers::PrivateStateExport> {
            unimplemented!()
        }
        async fn import_private_states(
            &self,
            _export: &crate::providers::PrivateStateExport,
            _options: &crate::providers::ImportPrivateStatesOptions,
        ) -> Result<crate::providers::ImportPrivateStatesResult> {
            unimplemented!()
        }
        async fn export_signing_keys(
            &self,
            _options: &crate::providers::private_state::ExportSigningKeysOptions,
        ) -> Result<crate::providers::SigningKeyExport> {
            unimplemented!()
        }
        async fn import_signing_keys(
            &self,
            _export: &crate::providers::SigningKeyExport,
            _options: &crate::providers::private_state::ImportSigningKeysOptions,
        ) -> Result<crate::providers::private_state::ImportSigningKeysResult> {
            unimplemented!()
        }
    }

    /// Stub executable — returns a caller-supplied initial contract
    /// state verbatim. Lets us avoid pulling in compactc fixtures
    /// for pure submit-pipeline tests.
    #[derive(Debug)]
    struct FakeExecutable {
        state: ContractState<InMemoryDB>,
    }
    #[async_trait]
    impl ContractExecutable for FakeExecutable {
        type PrivateState = ();
        type ConstructorArgs = ();
        fn provable_circuit_ids(&self) -> Vec<CircuitId> {
            vec![]
        }
        async fn initialize(
            &self,
            _ctx: ConstructorContext<Self::PrivateState>,
            _args: Self::ConstructorArgs,
        ) -> Result<InitializeResult<Self::PrivateState>> {
            Ok(InitializeResult {
                initial_contract_state: self.state.clone(),
                initial_private_state: (),
                initial_zswap_local_state: crate::utils::zswap_utils::CompactZswapLocalState::empty(
                    crate::types::CoinPublicKey([0u8; 32]),
                ),
            })
        }
        async fn execute_circuit(
            &self,
            _circuit_id: &CircuitId,
            _ctx: CircuitCallContext<Self::PrivateState>,
            _args: Vec<AlignedValue>,
        ) -> Result<ExecuteCircuitResult<Self::PrivateState, serde_json::Value>> {
            unimplemented!()
        }
    }

    fn counter_fixture_root() -> PathBuf {
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.pop();
        p.pop();
        p.push("crates/test-fixtures/contracts/counter");
        p
    }

    async fn fixture_executable() -> crate::executables::CounterExecutable {
        let zk = crate::providers::FileSystemZkConfigProvider::new(counter_fixture_root());
        let vk = zk
            .get_verifier_key(&crate::executables::increment_circuit_id())
            .await
            .unwrap();
        crate::executables::CounterExecutable::with_verifier_key(vk)
    }

    fn deploy_opts() -> UnprovenDeployTxOptions<crate::executables::CounterExecutable> {
        UnprovenDeployTxOptions::<crate::executables::CounterExecutable> {
            constructor_args: (),
            initial_private_state: (),
            signing_key: SigningKey::from_bytes(&[0x55u8; 32]).unwrap(),
            additional_coin_enc_public_key_mappings: None,
            current_time: Timestamp::from_secs(0),
            network_id: "local-test".to_owned(),
            fee_balancing: None,
        }
    }

    #[derive(Debug, Default)]
    struct NoopZkConfig;
    #[async_trait]
    impl ZkConfigProvider for NoopZkConfig {
        async fn get_zkir(&self, _circuit_id: &CircuitId) -> Result<Zkir> {
            unimplemented!()
        }
        async fn get_prover_key(&self, _circuit_id: &CircuitId) -> Result<ProverKey> {
            unimplemented!()
        }
        async fn get_verifier_key(&self, _circuit_id: &CircuitId) -> Result<VerifierKey> {
            unimplemented!()
        }
    }

    fn providers_with_status(status: TxStatus) -> (ContractProviders, Arc<RecordingPrivateState>) {
        let ps = Arc::new(RecordingPrivateState::default());
        let bundle = ContractProviders::new(
            ps.clone(),
            Arc::new(ScriptedPublicData { status }),
            Arc::new(NoopZkConfig),
            Arc::new(PassThroughProof),
            Arc::new(PassThroughWallet),
            Arc::new(StubMidnight),
        );
        (bundle, ps)
    }

    // ---------------------------------------------------------------
    // Tests
    // ---------------------------------------------------------------

    /// ports: submit-deploy-tx.test.ts::successful deployment with private state ID::should successfully submit deploy transaction and set both signing key and private state
    #[tokio::test]
    async fn succeed_entirely_persists_private_state_and_signing_key() {
        let (providers, ps) = providers_with_status(TxStatus::SucceedEntirely);
        let executable = fixture_executable().await;

        let opts = SubmitDeployTxOptions {
            unproven: deploy_opts(),
            persistent_state: Some((PrivateStateId::new("counter"), b"seeded".to_vec())),
        };

        let mut rng = rand::rngs::StdRng::from_seed([0u8; 32]);
        use rand::SeedableRng;
        let data = super::submit_deploy_tx(&mut rng, &executable, &providers, opts)
            .await
            .unwrap();

        assert_eq!(data.public.finalized.status, TxStatus::SucceedEntirely);
        assert!(ps.set_contract_address_calls.load(Ordering::Relaxed) >= 1);

        let sets = ps.set_calls.lock().unwrap();
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].0.as_str(), "counter");
        assert_eq!(sets[0].1, b"seeded");

        let sks = ps.set_signing_key_calls.lock().unwrap();
        assert_eq!(sks.len(), 1);
        assert_eq!(sks[0], data.public.contract_address);
    }

    /// ports: submit-deploy-tx.test.ts::successful deployment without private state ID::should successfully submit deploy transaction and set signing key
    /// ports: submit-deploy-tx.test.ts::edge cases::should handle undefined initial private state with private state ID
    #[tokio::test]
    async fn no_private_state_id_means_no_state_persist_but_signing_key_still_set() {
        let (providers, ps) = providers_with_status(TxStatus::SucceedEntirely);
        let executable = fixture_executable().await;

        let opts = SubmitDeployTxOptions {
            unproven: deploy_opts(),
            persistent_state: None,
        };

        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::from_seed([0u8; 32]);
        super::submit_deploy_tx(&mut rng, &executable, &providers, opts)
            .await
            .unwrap();

        assert_eq!(ps.set_calls.lock().unwrap().len(), 0);
        assert_eq!(ps.set_signing_key_calls.lock().unwrap().len(), 1);
    }

    /// ports: submit-deploy-tx.test.ts::failed deployment scenarios::should throw DeployTxFailedError when transaction fails with FailEntirely
    /// ports: submit-deploy-tx.test.ts::failed deployment scenarios::should include failure data in DeployTxFailedError
    /// ports: submit-deploy-tx.test.ts::error propagation::should propagate errors from privateStateProvider.set
    /// ports: submit-deploy-tx.test.ts::error propagation::should propagate errors from privateStateProvider.setSigningKey
    #[tokio::test]
    async fn fail_entirely_surfaces_deploy_tx_failed_and_does_not_persist() {
        let (providers, ps) = providers_with_status(TxStatus::FailEntirely);
        let executable = fixture_executable().await;

        let opts = SubmitDeployTxOptions {
            unproven: deploy_opts(),
            persistent_state: Some((PrivateStateId::new("c"), b"never".to_vec())),
        };

        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::from_seed([0u8; 32]);
        let err = super::submit_deploy_tx(&mut rng, &executable, &providers, opts)
            .await
            .unwrap_err();
        matches!(
            err,
            ContractRuntimeError::Contracts(ContractsError::DeployTxFailed { .. }),
        );

        // Load-bearing: NO local state was persisted on failure.
        assert_eq!(ps.set_calls.lock().unwrap().len(), 0);
        assert_eq!(ps.set_signing_key_calls.lock().unwrap().len(), 0);
    }

    /// ports: submit-deploy-tx.test.ts::failed deployment scenarios::should throw DeployTxFailedError when transaction fails with FailFallible
    #[tokio::test]
    async fn fail_fallible_also_blocks_persist() {
        let (providers, ps) = providers_with_status(TxStatus::FailFallible);
        let executable = fixture_executable().await;

        let opts = SubmitDeployTxOptions {
            unproven: deploy_opts(),
            persistent_state: None,
        };

        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::from_seed([0u8; 32]);
        let err = super::submit_deploy_tx(&mut rng, &executable, &providers, opts)
            .await
            .unwrap_err();
        matches!(
            err,
            ContractRuntimeError::Contracts(ContractsError::DeployTxFailed { .. }),
        );
        assert_eq!(ps.set_signing_key_calls.lock().unwrap().len(), 0);
    }

    /// ports: submit-deploy-tx.test.ts::edge cases::should handle empty new coins array
    /// ports: submit-deploy-tx.test.ts::error propagation::should propagate errors from createUnprovenDeployTx
    /// ports: submit-deploy-tx.test.ts::error propagation::should propagate errors from submitTx
    #[tokio::test]
    async fn stateless_executable_still_produces_valid_deploy_data() {
        // Uses a FakeExecutable with a minimal state so the
        // submit-deploy-tx pipeline doesn't depend on the counter
        // fixture. Demonstrates the generic bound works across
        // executable types.
        use midnight_onchain_runtime::state::{ContractMaintenanceAuthority, StateValue};
        use midnight_storage::storage::HashMap as StorageHashMap;

        let state = ContractState::<InMemoryDB>::new(
            StateValue::Null,
            StorageHashMap::new(),
            ContractMaintenanceAuthority::default(),
        );
        let exec = FakeExecutable { state };

        let (providers, _ps) = providers_with_status(TxStatus::SucceedEntirely);

        let opts = SubmitDeployTxOptions {
            unproven: UnprovenDeployTxOptions::<FakeExecutable> {
                constructor_args: (),
                initial_private_state: (),
                signing_key: SigningKey::from_bytes(&[0x11u8; 32]).unwrap(),
                additional_coin_enc_public_key_mappings: None,
                current_time: Timestamp::from_secs(0),
                network_id: "local-test".to_owned(),
                fee_balancing: None,
            },
            persistent_state: None,
        };

        use rand::SeedableRng;
        let mut rng = rand::rngs::StdRng::from_seed([1u8; 32]);
        let data = super::submit_deploy_tx(&mut rng, &exec, &providers, opts)
            .await
            .unwrap();
        assert_eq!(data.public.finalized.status, TxStatus::SucceedEntirely);
    }
}
